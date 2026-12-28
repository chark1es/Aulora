import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decodeEnvValue } from "../../update/env-value.mjs";

// These tests exercise the bash installer's argument/plan handling. They are
// skipped where bash is unavailable, and never run docker. A temp
// AULORA_ENV_FILE keeps them independent of any developer `.env`.

const INSTALL = fileURLToPath(new URL("../../../../install.sh", import.meta.url));
const REPO_ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

// The installer moves a clean checkout onto the newest release tag unless it is
// told not to. Tests run from whatever checkout CI gives them (often detached,
// without tags), so every run opts out unless it uses its own scratch repository.
process.env.AULORA_ALLOW_ANY_BRANCH = "1";

function hasBash() {
  const probe = spawnSync("bash", ["--version"], { encoding: "utf8" });
  return probe.status === 0;
}

// On Windows the `bash` on PATH is WSL, which neither receives Windows
// environment variables nor resolves `C:\...` script paths, so these tests run
// on Linux/macOS CI only.
const skip =
  process.platform === "win32"
    ? "run the installer tests on Linux or macOS"
    : hasBash()
      ? false
      : "bash is not available";

// The installer requires Compose 2.24+; stubs answer the version probe.
const VERSION_CASE = `if [ "$*" = "compose version --short" ]; then echo "\${COMPOSE_VERSION:-2.24.6}"; exit 0; fi`;
function dockerStub() {
  return `#!/usr/bin/env bash\n${VERSION_CASE}\nexit 0\n`;
}

function makeEnvDir() {
  return mkdtempSync(join(tmpdir(), "aulora-install-"));
}

// Every run gets the docker stub first on PATH, so no test needs Docker Compose
// on the host (in WSL, `docker` is a Desktop shim that may not answer at all).
function run(args, envDir, extraEnv = {}) {
  const bin = join(envDir, "docker-stub");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "docker"), dockerStub(), { mode: 0o755 });
  return spawnSync("bash", [INSTALL, ...args], {
    encoding: "utf8",
    input: "",
    env: {
      ...process.env,
      AULORA_ENV_FILE: join(envDir, ".env"),
      PATH: `${bin}:${process.env.PATH}`,
      ...extraEnv,
    },
  });
}

test("--help prints usage and exits zero", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(["--help"], dir);
    assert.equal(result.status, 0);
    assert.match(result.stdout, /self-host installer/);
    assert.match(result.stdout, /--dry-run/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("--dry-run plans the stack without changing anything", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(
      [
        "--dry-run",
        "--name",
        "Acme",
        "--email",
        "owner@acme.test",
        "--password",
        "correct-horse-battery-staple",
        "--port",
        "9090",
      ],
      dir,
    );
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /docker compose up -d --(no-)?build/);
    assert.match(result.stdout, /docker compose wait setup/);
    assert.match(result.stdout, /no changes made/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("--dry-run with --backups plans the backup profile", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(
      [
        "--dry-run",
        "--backups",
        "--email",
        "owner@acme.test",
        "--password",
        "correct-horse-battery-staple",
      ],
      dir,
    );
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /--profile backups up -d/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a short owner password is rejected", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(["--dry-run", "--email", "owner@acme.test", "--password", "short"], dir);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /at least 16 characters/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("an existing configuration prints its actual URL and owner without evaluating it", {
  skip,
}, () => {
  const dir = makeEnvDir();
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "docker"), dockerStub(), { mode: 0o755 });
    const file = join(dir, ".env");
    const content =
      'SITE_URL="http://localhost:18080"\nWEB_PORT=18080\nOWNER_EMAIL=owner@example.test\nUNUSED=$(touch should-not-exist)\n';
    writeFileSync(file, content);
    const result = spawnSync("bash", [INSTALL], {
      cwd: dir,
      encoding: "utf8",
      input: "",
      env: { ...process.env, AULORA_ENV_FILE: file, PATH: `${bin}:${process.env.PATH}` },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /Open http:\/\/localhost:18080 and sign in as owner@example.test/);
    assert.equal(readFileSync(file, "utf8"), content);
    assert.throws(() => readFileSync(join(dir, "should-not-exist")));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("--dry-run with --auto-update plans the host updater flag", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(
      [
        "--dry-run",
        "--auto-update",
        "--email",
        "owner@acme.test",
        "--password",
        "correct-horse-battery-staple",
      ],
      dir,
    );
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /AULORA_AUTO_UPDATE=true/);
    assert.match(result.stdout, /no changes made/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("an unknown option is rejected", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const result = run(["--nope"], dir);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /unknown option/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a fresh install writes a bot runner token before the stack starts", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "docker"), dockerStub(), { mode: 0o755 });
    const result = spawnSync(
      "bash",
      [INSTALL, "--email", "owner@acme.test", "--password", "correct horse battery staple"],
      {
        encoding: "utf8",
        input: "",
        env: {
          ...process.env,
          AULORA_ENV_FILE: join(dir, ".env"),
          PATH: `${bin}:${process.env.PATH}`,
        },
      },
    );
    assert.equal(result.status, 0, result.stderr);
    const env = readFileSync(join(dir, ".env"), "utf8");
    const token = env.match(/^BOT_RUNNER_TOKEN=(.*)$/m)?.[1] ?? "";
    assert.match(token, /^[A-Za-z0-9_-]{48,}$/);
    assert.match(env, /^BOT_RUNNER_ENABLED=true$/m);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("installer waits for Compose setup instead of launching a conflicting second setup", {
  skip,
}, () => {
  const dir = makeEnvDir();
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(
      join(dir, ".env"),
      "SITE_URL=http://localhost:18080\nOWNER_EMAIL=owner@example.test\n",
    );
    writeFileSync(
      join(bin, "docker"),
      `#!/usr/bin/env bash
${VERSION_CASE}
printf '%s\\n' "$*" >> "$INSTALL_TEST_LOG"
for arg in "$@"; do
  case "$arg" in
    up) touch "$INSTALL_SETUP_ACTIVE" ;;
    run) if [ -f "$INSTALL_SETUP_ACTIVE" ]; then
      echo 'Environment variables have changed during push' >&2
      exit 1
    fi ;;
    wait) rm -f "$INSTALL_SETUP_ACTIVE" ;;
  esac
done
exit 0
`,
      { mode: 0o755 },
    );
    const log = join(dir, "commands");
    const result = spawnSync("bash", [INSTALL], {
      encoding: "utf8",
      input: "",
      env: {
        ...process.env,
        AULORA_ENV_FILE: join(dir, ".env"),
        PATH: `${bin}:${process.env.PATH}`,
        INSTALL_TEST_LOG: log,
        INSTALL_SETUP_ACTIVE: join(dir, "setup-active"),
      },
    });
    assert.equal(result.status, 0, result.stderr);
    const commands = readFileSync(log, "utf8");
    assert.match(commands, / wait setup/);
    assert.ok(!commands.includes("run --rm setup"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("installer recreates the bot runner after setup so it reads the generated token", {
  skip,
}, () => {
  const dir = makeEnvDir();
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(
      join(dir, ".env"),
      "SITE_URL=http://localhost:18080\nOWNER_EMAIL=owner@example.test\n",
    );
    writeFileSync(
      join(bin, "docker"),
      `#!/usr/bin/env bash
${VERSION_CASE}
printf '%s\\n' "$*" >> "$INSTALL_TEST_LOG"
exit 0
`,
      { mode: 0o755 },
    );
    const log = join(dir, "commands");
    const result = spawnSync("bash", [INSTALL], {
      encoding: "utf8",
      input: "",
      env: {
        ...process.env,
        AULORA_ENV_FILE: join(dir, ".env"),
        PATH: `${bin}:${process.env.PATH}`,
        INSTALL_TEST_LOG: log,
      },
    });
    assert.equal(result.status, 0, result.stderr);
    const commands = readFileSync(log, "utf8").trim().split("\n");
    const setup = commands.findIndex((line) => line.includes("wait setup"));
    const runner = commands.findIndex(
      (line) =>
        line.includes("up -d --no-deps --force-recreate bot-runner") && line.includes("--env-file"),
    );
    assert.ok(setup !== -1, commands.join(" | "));
    assert.ok(runner > setup, `bot runner should start after setup: ${commands.join(" | ")}`);
    const transcriber = commands.findIndex(
      (line) =>
        line.includes("up -d --no-deps --force-recreate transcriber") &&
        line.includes("--env-file"),
    );
    assert.ok(transcriber > setup, `transcriber should start after setup: ${commands.join(" | ")}`);
    const gateway = commands.findIndex((line) =>
      line.endsWith("up -d --no-deps --force-recreate smtp-gateway"),
    );
    assert.ok(gateway > setup, `the mail gateway needs setup's secret: ${commands.join(" | ")}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// A scratch clone of a repository that publishes v1.0.0 and v1.1.0 (plus tags of
// a pre-release and of 2.0 that the installer must ignore). The clone sits on an older commit
// so the installer has to move it.
function releaseFixture() {
  const dir = makeEnvDir();
  const git = (cwd, ...args) => {
    const result = spawnSync(
      "git",
      [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t.test",
        "-c",
        "protocol.file.allow=always",
        ...args,
      ],
      { cwd, encoding: "utf8" },
    );
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  const upstream = join(dir, "upstream");
  mkdirSync(upstream, { recursive: true });
  git(upstream, "init", "-q", "-b", "main");
  cpSync(INSTALL, join(upstream, "install.sh"));
  mkdirSync(join(upstream, "infra/docker"), { recursive: true });
  for (const file of ["infra/docker/.env.example", "infra/docker/helpers.sh"]) {
    cpSync(join(REPO_ROOT, file), join(upstream, file));
  }
  const commit = (message) => {
    writeFileSync(join(upstream, "marker.txt"), message);
    git(upstream, "add", ".");
    git(upstream, "commit", "-q", "-m", message);
  };
  commit("one");
  git(upstream, "tag", "v1.0.0");
  commit("two");
  git(upstream, "tag", "v1.1.0");
  git(upstream, "tag", "v1.2.0-beta.1");
  commit("three");
  // 2.0 is another server. The installer of 1.x must not move there.
  for (const tag of ["v2.0.0", "v2.0.0-rc.1", "aulora-2.0.0"]) git(upstream, "tag", tag);
  const clone = join(dir, "clone");
  git(dir, "clone", "-q", upstream, clone);
  return { dir, clone, git, head: () => git(clone, "rev-parse", "HEAD") };
}

function runFrom(clone, dir, args, extraEnv = {}, docker = dockerStub()) {
  const bin = join(dir, "docker-stub");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "docker"), docker, { mode: 0o755 });
  // The pause between two downloads, noted instead of waited.
  writeFileSync(join(bin, "sleep"), '#!/bin/sh\necho "$1" >> "$0.log"\n', { mode: 0o755 });
  const env = {
    ...process.env,
    AULORA_ENV_FILE: join(dir, ".env"),
    PATH: `${bin}:${process.env.PATH}`,
  };
  env.AULORA_ALLOW_ANY_BRANCH = "";
  return spawnSync("bash", [join(clone, "install.sh"), ...args], {
    encoding: "utf8",
    input: "",
    env: { ...env, ...extraEnv },
  });
}
const OWNER = ["--email", "owner@acme.test", "--password", "correct-horse-battery-staple"];

test("a checkout off a release tag moves to the newest stable release and re-runs", {
  skip,
}, () => {
  const f = releaseFixture();
  try {
    const result = runFrom(f.clone, f.dir, [...OWNER, "--no-start"]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /checking out release v1\.1\.0/);
    assert.equal(f.head(), f.git(f.clone, "rev-list", "-n", "1", "v1.1.0"));
    assert.equal(f.git(f.clone, "rev-parse", "--abbrev-ref", "HEAD"), "HEAD");
    // The re-run reached the end of the installer.
    assert.match(result.stdout, /config ready/);
    assert.ok(existsSync(join(f.dir, ".env")));
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("a checkout already at a stable release tag is left alone", { skip }, () => {
  const f = releaseFixture();
  try {
    f.git(f.clone, "checkout", "-q", "--detach", "v1.0.0");
    const result = runFrom(f.clone, f.dir, [...OWNER, "--no-start"]);
    assert.equal(result.status, 0, result.stderr);
    assert.doesNotMatch(result.stdout, /checking out release/);
    assert.equal(f.head(), f.git(f.clone, "rev-list", "-n", "1", "v1.0.0"));
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("--dry-run reports the release it would use without switching", { skip }, () => {
  const f = releaseFixture();
  try {
    const before = f.head();
    const result = runFrom(f.clone, f.dir, [...OWNER, "--dry-run"]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /would check out release v1\.1\.0/);
    assert.equal(f.head(), before);
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("a dirty checkout is not switched and warns", { skip }, () => {
  const f = releaseFixture();
  try {
    const before = f.head();
    writeFileSync(join(f.clone, "marker.txt"), "local edit");
    const result = runFrom(f.clone, f.dir, [...OWNER, "--no-start"]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, /local changes/);
    assert.equal(f.head(), before);
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("--allow-any-branch and AULORA_ALLOW_ANY_BRANCH keep a non-release checkout", { skip }, () => {
  const f = releaseFixture();
  try {
    const before = f.head();
    const attempts = [
      { args: [...OWNER, "--no-start", "--allow-any-branch"], env: {} },
      { args: [...OWNER, "--no-start"], env: { AULORA_ALLOW_ANY_BRANCH: "1" } },
    ];
    for (const attempt of attempts) {
      const result = runFrom(f.clone, f.dir, attempt.args, attempt.env);
      assert.equal(result.status, 0, result.stderr);
      assert.doesNotMatch(result.stdout, /checking out release/);
      assert.equal(f.head(), before);
      rmSync(join(f.dir, ".env"), { force: true });
    }
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("a release checkout pulls images; a development checkout builds them", { skip }, () => {
  const f = releaseFixture();
  try {
    // The scratch repository has no packages/convex, so tag a checkout whose
    // env.ts declares the version the tag names.
    const writeVersion = (version) => {
      mkdirSync(join(f.clone, "packages/convex/convex/lib"), { recursive: true });
      writeFileSync(
        join(f.clone, "packages/convex/convex/lib/env.ts"),
        `export const AULORA_VERSION = "${version}";\n`,
      );
    };
    f.git(f.clone, "checkout", "-q", "--detach", "v1.0.0");
    writeVersion("1.0.0");
    f.git(f.clone, "add", ".");
    f.git(f.clone, "commit", "-q", "-m", "version");
    f.git(f.clone, "tag", "v1.0.1");
    writeVersion("1.0.1");
    const release = runFrom(f.clone, f.dir, [...OWNER, "--dry-run"]);
    assert.match(release.stdout, /docker compose pull/);
    assert.match(release.stdout, /up -d --no-build/);
    writeVersion("9.9.9");
    f.git(f.clone, "checkout", "-q", "--", ".");
    const development = runFrom(f.clone, f.dir, [...OWNER, "--dry-run", "--allow-any-branch"]);
    assert.match(development.stdout, /up -d --build/);
    assert.doesNotMatch(development.stdout, /docker compose pull/);
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

test("installer rejects Docker Compose older than 2.24 before touching anything", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "docker"), dockerStub(), { mode: 0o755 });
    for (const version of ["2.23.3", "1.29.2", ""]) {
      const result = spawnSync(
        "bash",
        [INSTALL, "--email", "owner@acme.test", "--password", "correct horse battery staple"],
        {
          encoding: "utf8",
          input: "",
          env: {
            ...process.env,
            AULORA_ENV_FILE: join(dir, ".env"),
            PATH: `${bin}:${process.env.PATH}`,
            COMPOSE_VERSION: version || "unknown",
          },
        },
      );
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /Docker Compose 2\.24 or newer is required/);
    }
    assert.equal(existsSync(join(dir, ".env")), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// Puts the clone on a release tag that its own version names, so the installer
// pulls the published images.
function atRelease(f) {
  mkdirSync(join(f.clone, "packages/convex/convex/lib"), { recursive: true });
  writeFileSync(
    join(f.clone, "packages/convex/convex/lib/env.ts"),
    'export const AULORA_VERSION = "1.0.1";\n',
  );
  f.git(f.clone, "add", ".");
  f.git(f.clone, "commit", "-q", "-m", "version");
  f.git(f.clone, "tag", "v1.0.1");
}

// Records each call with the image tag it would use, and fails as told.
const RECORDING_DOCKER = `#!/usr/bin/env bash
${VERSION_CASE}
printf '%s | %s\\n' "$*" "\${AULORA_IMAGE_TAG:-release}" >> "$CALLS"
case "$*" in
  *" pull web "*)
    if [ "\${INTERRUPT:-}" = 1 ]; then
      # Ctrl+C reaches the whole group, and Compose ends by itself.
      trap '' INT
      kill -INT 0
      exit 1
    fi
    [ "$(grep -c ' pull web ' "$CALLS")" -gt "\${FAILED_PULLS:-0}" ] || exit 1 ;;
  *" up -d --no-build") [ "\${FAIL_UP:-}" != 1 ] || exit 1 ;;
  *" wait setup") [ "\${FAIL_WAIT:-}" != 1 ] || exit 1 ;;
  *" ps -a -q setup") [ -z "\${SETUP_ENDED:-}" ] || echo setup-container ;;
  "wait setup-container") echo "$SETUP_ENDED" ;;
  *" logs "*) cat "$SETUP_LOG" ;;
esac
exit 0
`;

test("shows why the first steps failed, without passwords or tokens", { skip }, () => {
  for (const failure of ["FAIL_UP", "FAIL_WAIT"]) {
    const f = releaseFixture();
    try {
      atRelease(f);
      const log = join(f.dir, "setup-log");
      const token = "0123456789abcdef".repeat(3);
      writeFileSync(
        log,
        `setup-1  | [setup] ERROR: could not deploy the functions
setup-1  | rejected ${OWNER.at(-1)}
setup-1  | setup token: ${token}
postgres-init-1  | failed to fetch anonymous token
`,
      );
      const calls = join(f.dir, "calls");
      const env = { CALLS: calls, SETUP_LOG: log, [failure]: "1" };
      const result = runFrom(f.clone, f.dir, OWNER, env, RECORDING_DOCKER);
      assert.equal(result.status, 1);
      assert.match(result.stderr, /ERROR: could not deploy the functions/);
      assert.match(result.stderr, /failed to fetch anonymous token/);
      assert.match(result.stderr, /setup token: \*\*\*/);
      const output = result.stdout + result.stderr;
      assert.ok(!output.includes(token), "the token is hidden");
      assert.ok(!output.includes(OWNER.at(-1)), "the password is hidden");
      assert.match(readFileSync(calls, "utf8"), / logs .*postgres-init minio-init setup/);
      assert.doesNotMatch(result.stdout, /ready\. Open/);
    } finally {
      rmSync(f.dir, { recursive: true, force: true });
    }
  }
});

/** Installs a release whose first `failedPulls` downloads fail. */
function installWithPulls(failedPulls, use) {
  const f = releaseFixture();
  try {
    atRelease(f);
    const file = join(f.dir, "calls");
    const env = { CALLS: file, SETUP_LOG: "/dev/null", FAILED_PULLS: String(failedPulls) };
    const result = runFrom(f.clone, f.dir, OWNER, env, RECORDING_DOCKER);
    const calls = readFileSync(file, "utf8").trim().split("\n");
    const pauses = join(f.dir, "docker-stub/sleep.log");
    use({
      result,
      calls,
      pulls: calls.filter((call) => call.includes(" pull web ")),
      pauses: existsSync(pauses) ? readFileSync(pauses, "utf8").trim().split("\n") : [],
    });
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
}

test("a download that fails twice is repeated, and nothing is built", { skip }, () => {
  installWithPulls(2, ({ result, calls, pulls, pauses }) => {
    assert.equal(result.status, 0, result.stderr);
    assert.equal(pulls.length, 3);
    assert.deepEqual(pauses, ["5", "15"]);
    assert.match(result.stderr, /attempt 2 of 3\)\. Trying again in 15 seconds/);
    assert.ok(calls.some((call) => call.endsWith(" up -d --no-build | release")));
    assert.ok(!calls.some((call) => call.includes("--build")));
    assert.doesNotMatch(result.stdout, /WARNING/);
  });
});

test("after three failed downloads it says that it builds, and why", { skip }, () => {
  installWithPulls(3, ({ result, calls, pulls }) => {
    assert.equal(result.status, 0, result.stderr);
    assert.equal(pulls.length, 3);
    assert.match(result.stdout, /could not pull the published images in three attempts/);
    assert.match(result.stdout, /building them from source now instead/);
    assert.ok(calls.some((call) => call.endsWith(" up -d --build | local")));
  });
});

test("Ctrl+C during a download ends the installer at once", {
  skip: skip || (process.platform === "linux" ? false : "setsid is a Linux command"),
}, () => {
  const f = releaseFixture();
  try {
    atRelease(f);
    const calls = join(f.dir, "calls");
    const bin = join(f.dir, "docker-stub");
    mkdirSync(bin);
    writeFileSync(join(bin, "docker"), RECORDING_DOCKER, { mode: 0o755 });
    // A group of its own, as in a terminal, so the signal doesn't reach this test.
    const args = ["--wait", "bash", join(f.clone, "install.sh"), ...OWNER];
    const result = spawnSync("setsid", args, {
      encoding: "utf8",
      input: "",
      env: {
        ...process.env,
        AULORA_ALLOW_ANY_BRANCH: "",
        AULORA_ENV_FILE: join(f.dir, ".env"),
        PATH: `${bin}:${process.env.PATH}`,
        CALLS: calls,
        INTERRUPT: "1",
      },
    });
    assert.equal(result.status, 130, result.stderr);
    const lines = readFileSync(calls, "utf8").trim().split("\n");
    assert.equal(lines.filter((line) => line.includes(" pull web ")).length, 1);
    assert.ok(!lines.some((line) => line.includes(" up ")), "nothing is started or built");
    assert.doesNotMatch(result.stdout + result.stderr, /Trying again|from source/);
  } finally {
    rmSync(f.dir, { recursive: true, force: true });
  }
});

// Every character that .env treats in its own way.
const DIFFICULT = {
  name: "Theo's #1 team",
  email: "owner+first@example.test",
  words: ` two $words, \${ONE} #more "quoted" and 'single' \\ at the end\\`,
};

/** The values of an .env file, each of which may stand there once. */
function envValues(file) {
  const values = new Map();
  for (const line of readFileSync(file, "utf8").split("\n")) {
    const match = /^([A-Z0-9_]+)=(.*)$/.exec(line);
    if (match === null) continue;
    assert.ok(!values.has(match[1]), `${match[1]} is there twice`);
    values.set(match[1], decodeEnvValue(match[2]));
  }
  return values;
}

test("everything that is given to the installer arrives in .env", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const { name, email, words } = DIFFICULT;
    const given = ["--name", name, "--instance", "first-team", "--email", email];
    given.push("--password", words, "--port", "9090", "--site-url", "https://chat.example.test");
    const result = run([...given, "--no-start"], dir, { AULORA_OWNER_NAME: "Théo O'Neil" });
    assert.equal(result.status, 0, result.stderr);
    const file = join(dir, ".env");
    const values = envValues(file);
    assert.equal(values.get("OWNER_PASSWORD"), words);
    assert.equal(values.get("OWNER_EMAIL"), email);
    assert.equal(values.get("OWNER_NAME"), "Théo O'Neil");
    assert.equal(values.get("WORKSPACE_NAME"), name);
    assert.equal(values.get("INSTANCE_NAME"), "first-team");
    assert.equal(values.get("WEB_PORT"), "9090");
    assert.equal(values.get("SITE_URL"), "https://chat.example.test");
    for (const key of ["BOT_RUNNER_TOKEN", "TRANSCRIBER_TOKEN"])
      assert.match(values.get(key), /^[A-Za-z0-9_-]{48,}$/);
    // In place of the commented example, not next to it.
    assert.doesNotMatch(readFileSync(file, "utf8"), /^# *OWNER_[A-Z]+=/m);
    assert.equal(statSync(file).mode & 0o077, 0, "only its owner can read it");
    assert.ok(!result.stdout.includes(words), "the password is not printed");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a value with a line break is refused before anything is written", { skip }, () => {
  const dir = makeEnvDir();
  try {
    const words = "two lines of\nsixteen characters";
    const result = run(["--email", DIFFICULT.email, "--password", words, "--no-start"], dir);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /owner password must not contain a line break/);
    assert.equal(existsSync(join(dir, ".env")), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("running it again on a server whose owner was made in the app adds no owner", {
  skip,
}, () => {
  const dir = makeEnvDir();
  try {
    // As the installers up to 1.9.1 left it: the owner is only an example.
    const file = join(dir, ".env");
    const example = readFileSync(join(REPO_ROOT, "infra/docker/.env.example"), "utf8");
    writeFileSync(file, example);
    const result = run(["--email", DIFFICULT.email, "--password", DIFFICULT.words], dir);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(file, "utf8"), example);
    assert.match(result.stdout, /keeping the owner of this installation/);
    assert.match(result.stdout, /Open http:\/\/localhost:8080 and sign in\.\n/);
    assert.doesNotMatch(result.stdout, /sign in as/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a setup that ended before Compose looks for it counts by its result", { skip }, () => {
  for (const ended of ["0", "1"]) {
    const f = releaseFixture();
    try {
      atRelease(f);
      const calls = join(f.dir, "calls");
      // Compose before 5.6: "no containers for project".
      const env = { CALLS: calls, SETUP_LOG: "/dev/null", FAIL_WAIT: "1", SETUP_ENDED: ended };
      const result = runFrom(f.clone, f.dir, [...OWNER, "--backups"], env, RECORDING_DOCKER);
      const last = " --profile backups up -d --no-deps --no-build backup | release\n";
      const backups = readFileSync(calls, "utf8").includes(last);
      assert.equal(result.status, Number(ended), result.stderr);
      assert.equal(backups, ended === "0", "what follows setup only runs after a good one");
      assert.equal(/ready\. Open/.test(result.stdout), ended === "0");
    } finally {
      rmSync(f.dir, { recursive: true, force: true });
    }
  }
});
