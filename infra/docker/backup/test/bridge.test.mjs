/* eslint-disable security/detect-non-literal-fs-filename -- Paths are an isolated temp fixture or this checkout, never request data. */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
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
import { readinessFixture, writeSnapshot } from "./snapshot-fixture.mjs";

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
if (command === "export") {
  fs.copyFileSync(process.env.FAKE_SNAPSHOT, process.argv[process.argv.indexOf("--path") + 1]);
} else if (command === "env") {
  state.minimum = name === "set" ? process.argv[6] : null;
} else if (name === "bridge:readiness") {
  result = state.readiness;
} else if (name === "server:publicConfig") {
  result = { clientVersion: { minClientVersion: state.minimum }, auth: { providers: [] } };
} else if (name === "bridge:jobs") {
  const phase = state.readiness.freeze.phase;
  result = { jobs: state.jobs[phase] ?? [], isDone: true, cursor: "" };
} else if (name === "bridge:holdJobs") {
  state.held = JSON.parse(json).ids;
  state.jobs.frozen = [];
  result = { held: state.held.length };
} else if (name === "bridge:drain") {
  state.readiness.freeze.phase = "draining";
  result = { phase: "draining" };
} else if (name === "bridge:endCalls") {
  result = { ended: 0, remaining: false };
} else if (name === "bridge:freeze") {
  state.readiness.freeze.phase = "frozen";
  result = { phase: "frozen" };
} else if (name === "bridge:unfreeze") {
  result = { restored: 0, remaining: false };
}
fs.writeFileSync(path, JSON.stringify(state));
if (result !== null) console.log(JSON.stringify(result, null, 2));
`;

async function stack(run, changes = {}) {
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
    const state = { calls: [], jobs: {}, minimum: null, readiness: readinessFixture(), ...changes };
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
            BRIDGE_DRAIN_TIMEOUT: "0.05",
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

test("freeze waits for due jobs, then holds the later ones", { skip }, async () => {
  const due = { id: "job1", name: "messages.js:next", state: "pending", scheduledTime: 0 };
  const later = { ...due, id: "job2", scheduledTime: Date.now() + 86_400_000 };
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 1);
      assert.match(result.output, /messages.js:next/);
      assert.ok(!state().calls.includes("bridge:freeze"));
    },
    { readiness: phase("draining"), jobs: { draining: [due] } },
  );
  await stack(
    async ({ bridge, state }) => {
      const result = await bridge("freeze");
      assert.equal(result.status, 0, result.output);
      assert.deepEqual(state().held, ["job2"]);
    },
    { readiness: phase("draining"), jobs: { draining: [later], frozen: [later] } },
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

test("gate sets and clears the minimum client version", { skip }, async () => {
  await stack(async ({ bridge, state }) => {
    assert.equal((await bridge("gate", "2.0.0")).status, 0);
    assert.equal(state().minimum, "2.0.0");
    assert.equal((await bridge("gate", "off")).status, 0);
    assert.equal(state().minimum, null);
    assert.equal((await bridge("gate", "two")).status, 1);
  });
});
