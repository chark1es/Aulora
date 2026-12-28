/* eslint-disable security/detect-non-literal-fs-filename -- Paths are an isolated temp fixture or this checkout, never request data. */
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { timestamp } from "../backup-plan.mjs";
import { FREEZE, readinessFixture, writeSnapshot } from "./snapshot-fixture.mjs";

const BRIDGE = fileURLToPath(new URL("../bridge.mjs", import.meta.url));
const skip = process.platform === "win32";

/** A stand-in for the Convex CLI over a JSON state file, recording every call. */
const FAKE_CONVEX = `#!/usr/bin/env node
const fs = require("node:fs");
const [, command, name, json] = process.argv.slice(2);
const path = process.env.FAKE_STATE;
const state = JSON.parse(fs.readFileSync(path, "utf8"));
state.calls.push(command === "run" ? name : command + " " + name);
let result = null;
// Somebody unfreezes the server at this call, and freezes it again.
if (state.refreeze?.at === (command === "run" ? name : command)) {
  Object.assign(state.readiness.freeze, state.refreeze.to);
}
if (command === "export") {
  fs.copyFileSync(process.env.FAKE_SNAPSHOT, process.argv[process.argv.indexOf("--path") + 1]);
} else if (command === "env") {
  state.minimum = name === "set" ? process.argv[6] : null;
} else if (name === "bridge:readiness") {
  result = state.readiness;
} else if (name === "bridge:driveBackfill") {
  const { key } = JSON.parse(json);
  const step = state.steps[key].shift();
  if (step === "frozen") state.readiness.freeze.phase = "frozen";
  if (typeof step === "string") {
    fs.writeFileSync(path, JSON.stringify(state));
    process.exit(1);
  }
  result = { first: 0, next: step.processed, last: 1000, done: false, ...step };
  if (step.done) state.readiness.backfills[key] = true;
} else if (name === "server:publicConfig") {
  result = { clientVersion: { minClientVersion: state.minimum }, auth: { providers: [] } };
} else if (name === "bridge:scanJobs") {
  // Each phase lists its scans in order. The last one repeats, unless it was held.
  const { hold, since } = JSON.parse(json);
  const scans = state.jobs[state.paused ? "pausing" : state.readiness.freeze.phase] ?? [[]];
  const jobs = scans.length > 1 ? scans.shift() : scans[0];
  const held = hold ? jobs.filter((job) => job.state !== "inProgress").map((job) => job.id) : [];
  state.held.push(...held);
  if (hold && scans[0] === jobs) state.jobs.frozen = [jobs.filter((job) => !held.includes(job.id))];
  state.since.push(since ?? null);
  result = { jobs, held: held.length, seen: jobs.length, oldest: null, isDone: true, cursor: "" };
} else if (name === "bridge:pauseJobs") {
  state.paused = true;
} else if (name === "bridge:drain") {
  const { freeze } = state.readiness;
  if (freeze.phase === "open") freeze.phase = "draining";
  result = { phase: freeze.phase };
} else if (name === "bridge:endCalls") {
  result = { ended: 0, remaining: false };
} else if (name === "bridge:freeze") {
  state.readiness.freeze.phase = "frozen";
  state.paused = false;
  result = { phase: "frozen" };
} else if (name === "bridge:unfreeze") {
  result = { restored: 0, remaining: false };
}
fs.writeFileSync(path, JSON.stringify(state));
if (result !== null) console.log(JSON.stringify(result, null, 2));
`;

async function stack(run, { timeout = "30", ...changes } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "aulora-bridge-"));
  const engine = createServer((_request, response) => response.end("synthetic-engine"));
  await new Promise((resolve) => engine.listen(0, "127.0.0.1", resolve));
  try {
    const bin = join(directory, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "bunx"), FAKE_CONVEX, { mode: 0o755 });
    writeFileSync(join(bin, "pg_dump"), "#!/bin/sh\necho synthetic dump\n", { mode: 0o755 });
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({ version: "1.9.1", dependencies: { convex: "1.48.0" } }),
    );
    const statePath = join(directory, "state.json");
    const state = {
      calls: [],
      held: [],
      jobs: {},
      minimum: null,
      paused: false,
      since: [],
      steps: {},
      readiness: readinessFixture(),
      ...changes,
    };
    writeFileSync(statePath, JSON.stringify(state));
    writeSnapshot(join(directory, "snapshot.zip"));
    const bridge = (...args) =>
      new Promise((resolve, reject) => {
        let output = "";
        const child = spawn(process.execPath, [BRIDGE, ...args], {
          env: {
            PATH: `${bin}:${process.env.PATH}`,
            FAKE_STATE: statePath,
            FAKE_SNAPSHOT: join(directory, "snapshot.zip"),
            CONVEX_PROJECT_DIR: directory,
            CONVEX_SELF_HOSTED_URL: `http://127.0.0.1:${engine.address().port}`,
            BACKUP_DIR: join(directory, "backup"),
            AULORA_SOURCE_VERSION: "1.9.1",
            AULORA_SOURCE_REVISION: "c".repeat(40),
            AULORA_ENGINE_IMAGE: `engine@sha256:${"d".repeat(64)}`,
            BRIDGE_POLL_MS: "1",
            BRIDGE_DRAIN_TIMEOUT: timeout,
            BACKUP_LOCK_WAIT: "0",
          },
        });
        child.stdout.on("data", (data) => {
          output += data;
        });
        child.stderr.on("data", (data) => {
          output += data;
        });
        child.on("error", reject);
        child.on("close", (status) => resolve({ status, output }));
      });
    return await run({
      bridge,
      directory,
      state: () => JSON.parse(readFileSync(statePath, "utf8")),
    });
  } finally {
    engine.close();
    rmSync(directory, { recursive: true, force: true });
  }
}

function phase(name) {
  const readiness = readinessFixture();
  readiness.freeze.phase = name;
  return readiness;
}

test("drain is refused until the backfills finish", { skip }, async () => {
  const readiness = phase("open");
  readiness.backfills.memberRoles = false;
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("drain");
      assert.equal(result.status, 1);
      assert.match(result.output, /memberRoles/);
      assert.ok(!state().calls.includes("bridge:drain"));
    },
    { readiness },
  );
});

const drives = (calls) => calls.filter((name) => name === "bridge:driveBackfill").length;

test("prepare runs the pages itself, and says how far it is", { skip }, async () => {
  const readiness = phase("open");
  Object.assign(readiness.backfills, { memberRoles: false, attachmentScopes: false });
  const steps = {
    memberRoles: [{ processed: 1000, done: true }],
    // The server can refuse a page, and people wait for it no longer than for another.
    attachmentScopes: [
      { processed: 100 },
      "refused",
      { processed: 700 },
      { processed: 1234, done: true },
    ],
  };
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("prepare");
      assert.equal(result.status, 0, result.output);
      assert.match(result.output, /\(which roles each member has\): 1,000 rows, finished/);
      assert.match(result.output, /old messages belong\): 700 rows, less than a minute left/);
      assert.match(result.output, /1,234 rows, finished/);
      assert.match(result.output, /Trying again/);
      assert.match(result.output, /every backfill has finished/);
      assert.equal(drives(state().calls), 5);
    },
    { readiness, steps },
  );
});

test("prepare gives up when nothing moves, and names what it waits for", { skip }, async () => {
  const stuck = phase("open");
  stuck.backfills.attachmentScopes = false;
  const steps = { attachmentScopes: Array.from({ length: 200 }, () => ({ processed: 500 })) };
  await stack(
    async ({ bridge }) => {
      const result = await bridge("prepare");
      assert.equal(result.status, 1);
      assert.match(result.output, /nothing has moved.*attachmentScopes \(to which channel/);
    },
    { readiness: stuck, steps, timeout: "0.2" },
  );
  const refused = { attachmentScopes: Array.from({ length: 5 }, () => "refused") };
  await stack(
    async ({ bridge, state }) => {
      assert.equal((await bridge("prepare")).status, 1);
      assert.equal(drives(state().calls), 5);
    },
    { readiness: stuck, steps: refused },
  );
  const setup = phase("open");
  setup.backfills.setupMigrations = false;
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("prepare");
      assert.match(result.output, /setupMigrations \(one-time changes, which .\/deploy.sh makes\)/);
      assert.equal(drives(state().calls), 0);
    },
    { readiness: setup, timeout: "0" },
  );
});

test("prepare says in words that the server is frozen", { skip }, async () => {
  const works = (calls) => calls.filter((name) => name !== "bridge:readiness");
  await stack(
    async ({ bridge, state }) => {
      const again = await bridge("prepare");
      assert.equal(again.status, 0, again.output);
      assert.match(again.output, /the server is frozen.*Nothing is left to do/);
      assert.deepEqual(works(state().calls), []);
      const drained = await bridge("drain");
      assert.equal(drained.status, 0, drained.output);
      assert.match(drained.output, /frozen already/);
      assert.doesNotMatch(drained.output, /still accepted/);
    },
    { readiness: phase("frozen") },
  );
  const open = phase("frozen");
  open.backfills.attachmentScopes = false;
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("prepare");
      assert.equal(result.status, 1);
      assert.match(result.output, /can't be finished now: attachmentScopes.*bridge unfreeze/);
      assert.deepEqual(works(state().calls), []);
    },
    { readiness: open },
  );
  // Somebody else freezes it while the pages run.
  const meanwhile = phase("open");
  meanwhile.backfills.attachmentScopes = false;
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("prepare");
      assert.equal(result.status, 1);
      assert.match(result.output, /can't be finished now/);
      assert.equal(drives(state().calls), 2);
    },
    { readiness: meanwhile, steps: { attachmentScopes: [{ processed: 500 }, "frozen"] } },
  );
});

test("status shows how many rows a backfill has read", { skip }, async () => {
  const readiness = phase("open");
  readiness.backfills.attachmentScopes = false;
  readiness.migrations.progress = [{ key: "attachmentScopes", processed: 1500 }];
  await stack(
    async ({ bridge }) => {
      const { output } = await bridge("status");
      assert.match(output, /backfill attachmentScopes: NOT finished \(1500 rows\)/);
      assert.match(output, /backfill memberRoles: finished\n/);
    },
    { readiness },
  );
});

function job(id, name = "notifications.js:dispatchForMessage", changes = {}) {
  return { id, name, state: "pending", createdAt: 1500, scheduledTime: 0, ...changes };
}

test("freeze waits for due jobs, then holds the later ones", { skip }, async () => {
  const due = job("job1", "messages.js:next");
  const later = job("job2", "messages.js:next", { scheduledTime: Date.now() + 86_400_000 });
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 1);
      assert.match(result.output, /messages.js:next/);
      assert.ok(!state().calls.includes("bridge:freeze"));
    },
    { readiness: phase("draining"), jobs: { draining: [[due]] }, timeout: "0.05" },
  );
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      assert.deepEqual(state().held, ["job2"]);
    },
    { readiness: phase("draining"), jobs: { draining: [[later]], frozen: [[later]] } },
  );
});

test("freeze works on a server that always has a due job", { skip }, async () => {
  const running = (id) => job(id, undefined, { state: "inProgress" });
  // Every scan shows another message's job, and never none.
  const jobs = {
    draining: [[job("job1")], [job("job1"), job("job2")], [job("job3")], [job("job4")]],
    pausing: [[running("job4")], [running("job4"), job("job5")], [job("job5"), running("job6")]],
    frozen: [[job("job5"), job("job7", "roles.js:detachRole", { state: "failed" })]],
  };
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      const { calls, held } = state();
      assert.ok(calls.indexOf("bridge:pauseJobs") < calls.indexOf("bridge:freeze"));
      // Both the waiting job and the refused one are kept for a rollback.
      assert.deepEqual(held, ["job5", "job7"]);
    },
    { readiness: phase("draining"), jobs },
  );
});

test("freeze lets a deletion finish its further steps, within the time", { skip }, async () => {
  const step = (id) => [job(id, "kanbanCleanup.js:cleanupBoard")];
  const draining = [step("step1"), step("step1"), step("step2"), step("step3"), []];
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      const before = state().calls.slice(0, state().calls.indexOf("bridge:pauseJobs"));
      assert.equal(before.filter((name) => name === "bridge:scanJobs").length, draining.length);
    },
    { readiness: phase("draining"), jobs: { draining } },
  );
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      assert.match(result.output, /held unfinished: kanbanCleanup.js:cleanupBoard/);
      assert.deepEqual(state().held, ["step2"]);
    },
    {
      readiness: phase("draining"),
      jobs: { draining: [step("step1"), step("step2")], frozen: [step("step2")] },
      timeout: "3",
    },
  );
});

test("freeze does not begin while an action is still running", { skip }, async () => {
  const running = job("job1", "transcriptionActions.js:summarize", { state: "inProgress" });
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 1);
      assert.match(result.output, /transcriptionActions.js:summarize; run the command again/);
      assert.ok(!state().calls.includes("bridge:freeze"));
    },
    { readiness: phase("draining"), jobs: { pausing: [[running]] }, timeout: "0.05" },
  );
});

test("a frozen server's jobs are kept until two looks find none", { skip }, async () => {
  const running = job("old", "transcriptionActions.js:summarize", { state: "inProgress" });
  const readiness = phase("frozen");
  readiness.freeze.jobsPausedAt = 1900;
  const frozen = [[job("a"), running], [running], [job("b")], [], [job("c")], [], []];
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      const { held, since } = state();
      assert.deepEqual(held, ["a", "b", "c"]);
      // All are looked at while one is running, and afterwards only the newest.
      assert.deepEqual(since, [null, null, null, 1900, 1900, 1900, 1900]);
      assert.match(result.output, /1 waiting jobs are kept. Still running: transcriptionActions/);
      assert.match(result.output, /3 waiting jobs are kept/);
    },
    { readiness, jobs: { frozen } },
  );
  await stack(
    async ({ bridge }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 1);
      assert.match(result.output, /did not finish in time: transcriptionActions/);
    },
    { readiness, jobs: { frozen: [[running]] }, timeout: "0.05" },
  );
});

test("freeze looks at old jobs once, and says who can write", { skip }, async () => {
  const jobs = { draining: [[job("job1", undefined, { createdAt: 700 })], []] };
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      // The oldest job that was due, then all for running ones, then all to keep them.
      assert.deepEqual(state().since.slice(0, 4), [null, 700, null, null]);
      const lines = result.output.split("\n");
      const at = (text) => lines.findIndex((line) => line.includes(text));
      assert.ok(at("people can still write") >= 0);
      assert.ok(at("people can still write") < at("nobody can write any more"));
    },
    { readiness: phase("draining"), jobs },
  );
});

test("unfreeze first keeps what an interrupted freeze left behind", { skip }, async () => {
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("unfreeze");
      assert.equal(result.status, 0, result.output);
      const { calls, held } = state();
      assert.deepEqual(held, ["job1"]);
      assert.ok(calls.indexOf("bridge:scanJobs") < calls.indexOf("bridge:unfreeze"));
    },
    { readiness: phase("frozen"), jobs: { frozen: [[job("job1")]] } },
  );
});

test("export refuses a server that is not frozen", { skip }, async () => {
  await stack(
    async ({ bridge, directory }) => {
      assert.equal((await bridge("export")).status, 1);
      assert.ok(!existsSync(join(directory, "backup")));
    },
    { readiness: phase("draining") },
  );
});

test("export writes a verifiable directory and verify accepts it", { skip }, async () => {
  await stack(async ({ bridge, directory }) => {
    const result = await bridge("export");
    assert.equal(result.status, 0, result.output);
    const parent = join(directory, "backup", "bridge");
    const [run] = readdirSync(parent);
    assert.deepEqual(readdirSync(join(parent, run)).sort(), [
      "convex.zip",
      "manifest.json",
      "manifest.sha256",
      "postgres.dump",
    ]);
    const manifest = JSON.parse(readFileSync(join(parent, run, "manifest.json"), "utf8"));
    assert.equal(manifest.source.released, true);
    assert.equal(manifest.source.engineReported, "synthetic-engine");
    const verified = await bridge("verify", join(parent, run));
    assert.equal(verified.status, 0, verified.output);
  });
});

test("a refused export leaves no private data behind", { skip }, async () => {
  const readiness = readinessFixture();
  readiness.backfills.attachmentScopes = false;
  await stack(
    async ({ bridge, directory }) => {
      const result = await bridge("export");
      assert.equal(result.status, 1);
      assert.match(result.output, /attachmentScopes/);
      assert.deepEqual(readdirSync(join(directory, "backup", "bridge")), []);
    },
    { readiness },
  );
});

test("an export belongs to one freeze from its beginning to its end", { skip }, async () => {
  // The snapshot is always from FREEZE.
  const cases = [
    { begun: { id: "earlier", frozenAt: 1500 }, at: "export", to: FREEZE },
    { begun: { ...FREEZE, frozenAt: 1500 }, at: "export", to: FREEZE },
    { begun: FREEZE, at: "bridge:scanJobs", to: { id: "later", frozenAt: 3000 } },
    { begun: FREEZE, at: "bridge:scanJobs", to: { id: null, phase: "open", frozenAt: null } },
  ];
  for (const { begun, at, to } of cases) {
    const readiness = readinessFixture();
    Object.assign(readiness.freeze, begun);
    await stack(
      async ({ bridge, directory }) => {
        const result = await bridge("export");
        assert.equal(result.status, 1, result.output);
        assert.match(result.output, /unfrozen during the export/);
        assert.deepEqual(readdirSync(join(directory, "backup", "bridge")), []);
      },
      { readiness, refreeze: { at, to } },
    );
  }
});

test("an export never touches the directory of another one", { skip }, async () => {
  await stack(async ({ bridge, directory }) => {
    const parent = join(directory, "backup", "bridge");
    // Other exports have every second in which this one can begin.
    const now = Date.now();
    const others = Array.from({ length: 300 }, (_, second) => timestamp(now + second * 1000));
    for (const other of others) {
      mkdirSync(join(parent, other), { recursive: true });
      writeFileSync(join(parent, other, "postgres.dump"), other);
    }
    const result = await bridge("export");
    assert.equal(result.status, 1, result.output);
    assert.match(result.output, /belongs to another export/);
    assert.deepEqual(readdirSync(parent).sort(), others);
    for (const other of others) {
      assert.deepEqual(readdirSync(join(parent, other)), ["postgres.dump"]);
      assert.equal(readFileSync(join(parent, other, "postgres.dump"), "utf8"), other);
    }
  });
});

test("an export waits for the lock that backups take", {
  skip: skip || spawnSync("flock", ["--version"]).error !== undefined,
}, async () => {
  await stack(async ({ bridge, directory }) => {
    const volume = join(directory, "backup");
    mkdirSync(volume);
    const backup = spawn("flock", [volume, "sh", "-c", "echo locked; cat"]);
    const ended = new Promise((resolve) => backup.on("close", resolve));
    await new Promise((resolve) => backup.stdout.once("data", resolve));
    const early = await bridge("export");
    assert.equal(early.status, 1, early.output);
    assert.match(early.output, /waiting for a backup or an export/);
    assert.match(early.output, /ERROR: another backup or export is still running/);
    assert.deepEqual(readdirSync(join(volume, "bridge")), []);
    backup.stdin.end();
    await ended;
    const result = await bridge("export");
    assert.equal(result.status, 0, result.output);
  });
});

test("gate sets and clears the minimum client version", { skip }, async () => {
  await stack(async ({ bridge, state }) => {
    assert.equal((await bridge("gate", "2.0.0")).status, 0);
    assert.equal(state().minimum, "2.0.0");
    assert.equal((await bridge("gate", "off")).status, 0);
    assert.equal(state().minimum, null);
    assert.equal((await bridge("gate", "two")).status, 1);
  });
});
