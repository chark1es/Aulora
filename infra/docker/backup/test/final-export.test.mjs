/* eslint-disable security/detect-non-literal-fs-filename -- Paths are an isolated temp fixture or this checkout, never request data. */
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, truncateSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildManifest, ExportError, verifyExport } from "../final-export.mjs";
import { FREEZE, readinessFixture, sha256, snapshotRows, writeSnapshot } from "./snapshot-fixture.mjs";

const ENGINE = `ghcr.io/convex/convex-backend@sha256:${"a".repeat(64)}`;

function facts(changes = {}) {
  return {
    createdAt: 3000,
    readiness: readinessFixture(),
    source: {
      version: "1.9.1",
      imageVersion: "1.9.1",
      revision: "b".repeat(40),
      released: true,
      allowUnreleased: false,
      engine: ENGINE,
      engineReported: "synthetic",
      dependencies: { convex: "1.48.0" },
    },
    providers: [],
    jobs: [],
    objectStore: null,
    ...changes,
  };
}

async function withExport(run, rows = snapshotRows(), objects = undefined) {
  const directory = mkdtempSync(join(tmpdir(), "aulora-final-export-"));
  try {
    writeSnapshot(join(directory, "convex.zip"), rows, objects);
    writeFileSync(join(directory, "postgres.dump"), "synthetic dump");
    return await run(directory);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

async function refusal(changes, rows, objects) {
  return await withExport(
    async (directory) => {
      try {
        await buildManifest(directory, facts(changes));
      } catch (error) {
        assert.ok(error instanceof ExportError, String(error));
        return error.problems.join("\n");
      }
      return assert.fail("the export was accepted");
    },
    rows,
    objects,
  );
}

test("the manifest records counts and digests of every table and file", async () => {
  await withExport(async (directory) => {
    const manifest = await buildManifest(directory, facts());
    const messages = snapshotRows()
      .messages.map((row) => `${JSON.stringify(row)}\n`)
      .join("");
    assert.deepEqual(manifest.tables.messages, {
      rows: 2,
      bytes: Buffer.byteLength(messages),
      sha256: sha256(messages),
    });
    assert.equal(manifest.tables["_components/betterAuth/user"].rows, 1);
    // A table without an entry is recorded as empty, not left out.
    assert.equal(manifest.tables.bans.rows, 0);
    const bytes = Buffer.from("sealed synthetic bytes");
    assert.deepEqual(manifest.storage, {
      objects: 1,
      bytes: bytes.length,
      sha256: sha256(`blob1 ${sha256(bytes)} ${bytes.length}\n`),
      unreferenced: 0,
      missing: [],
    });
    assert.deepEqual(manifest.encryption.used, [
      { keyVersion: "1", envelopes: 1, files: 1 },
      { keyVersion: "2", envelopes: 1, files: 0 },
    ]);
    assert.deepEqual(manifest.encryption.requiredSecrets, [
      "AULORA_ENCRYPTION_KEY",
      "BETTER_AUTH_SECRET",
    ]);
    assert.deepEqual(manifest.freeze, FREEZE);
    assert.deepEqual(manifest.jobs, { held: { "scheduledCalls.js:openOne": 1 }, refused: {} });
    assert.deepEqual(manifest.externalObjects, []);
    assert.equal(
      manifest.artifacts.snapshot.sha256,
      sha256(readFileSync(join(directory, "convex.zip"))),
    );
  });
});

test("an unfinished backfill or an open server refuses the export", async () => {
  const readiness = readinessFixture();
  readiness.backfills.memberRoles = false;
  readiness.freeze.phase = "draining";
  const problems = await refusal({ readiness });
  assert.match(problems, /backfill memberRoles has not finished/);
  assert.match(problems, /not frozen/);
});

test("a snapshot from before the freeze is refused", async () => {
  const rows = snapshotRows();
  rows.bridgeFreeze = [];
  assert.match(await refusal({}, rows), /not taken during this freeze/);
  rows.bridgeFreeze = [{ _id: FREEZE.id, phase: "frozen", frozenAt: 1 }];
  assert.match(await refusal({}, rows), /not taken during this freeze/);
});

test("a Better Auth row written after the freeze is refused", async () => {
  for (const field of ["_creationTime", "createdAt", "updatedAt"]) {
    const rows = snapshotRows();
    rows["_components/betterAuth/user"][0][field] = FREEZE.frozenAt + 1;
    assert.match(await refusal({}, rows), /betterAuth\/user has a row written after the freeze/);
  }
  // A table without its own visitor is checked as well.
  const verification = snapshotRows();
  verification["_components/betterAuth/verification"] = [
    { _id: "code1", createdAt: FREEZE.frozenAt + 1 },
  ];
  assert.match(await refusal({}, verification), /betterAuth\/verification has a row/);
});

test("rows a frozen server may still write do not refuse the export", async () => {
  const rows = snapshotRows();
  const late = { _creationTime: FREEZE.frozenAt + 1, createdAt: FREEZE.frozenAt + 1 };
  rows["_components/betterAuth/session"] = [{ _id: "session1", ...late }];
  rows["_components/betterAuth/jwks"] = [{ _id: "key1", ...late }];
  rows["_components/betterAuth/user"][0].updatedAt = FREEZE.frozenAt;
  await withExport(async (directory) => {
    await buildManifest(directory, facts());
  }, rows);
});

test("the manifest counts what an interrupted sign-up or deletion leaves", async () => {
  const rows = snapshotRows();
  rows["_components/betterAuth/user"].push({ _id: "user2" });
  rows.members.push({ _id: "member2", userId: "deleted" }, { _id: "member3", userId: "bot_1" });
  rows.bots = [{ _id: "1", userId: "bot_1" }];
  await withExport(async (directory) => {
    const { identity } = await buildManifest(directory, facts());
    assert.equal(identity.usersWithoutSignIn, 1);
    assert.equal(identity.membersWithoutUser, 1);
  }, rows);
});

test("missing Better Auth data, owners and keys are refused", async () => {
  const rows = snapshotRows();
  delete rows["_components/betterAuth/user"];
  assert.match(await refusal({}, rows), /no Better Auth data/);
  const orphan = snapshotRows();
  orphan["_components/betterAuth/user"] = [{ _id: "user2" }];
  assert.match(await refusal({}, orphan), /owner user1 has no account/);
  const unknown = snapshotRows();
  unknown.messages[0].ciphertext = "aulora-sse-v1.9.iv.body";
  assert.match(await refusal({}, unknown), /key version 9/);
});

test("damaged, missing and unknown stored files are refused", async () => {
  assert.match(await refusal({}, snapshotRows(), {}), /blob1 is missing/);
  assert.match(
    await refusal({}, snapshotRows(), { "blob1.bin": Buffer.from("other bytes") }),
    /blob1 does not match/,
  );
  const rows = snapshotRows();
  rows.members[0].avatarStorageId = "lost";
  assert.match(await refusal({}, rows), /members member1 refers to a missing stored object/);
  await withExport(async (directory) => {
    const manifest = await buildManifest(directory, facts({ acceptMissing: true }));
    assert.deepEqual(manifest.storage.missing, [
      { table: "members", id: "member1", column: "avatarStorageId", storageId: "lost" },
    ]);
  }, rows);
});

test("a listed table with no entry is refused", async () => {
  const rows = { ...snapshotRows(), _tables: [{ name: "reactions" }, { name: "messages" }] };
  assert.match(await refusal({}, rows), /table reactions is missing/);
});

test("a job left in the scheduler and an unreleased image are refused", async () => {
  const { source } = facts();
  const problems = await refusal({
    jobs: [{ name: "calls.js:sweep", state: "pending" }],
    source: { ...source, released: false, imageVersion: "1.9.0" },
  });
  assert.match(problems, /calls.js:sweep is still scheduled/);
  assert.match(problems, /not a release build/);
  assert.match(problems, /image is 1.9.0/);
});

test("verify accepts an untouched copy and names changed files", async () => {
  await withExport(async (directory) => {
    const text = JSON.stringify(await buildManifest(directory, facts()));
    writeFileSync(join(directory, "manifest.json"), text);
    writeFileSync(join(directory, "manifest.sha256"), `${sha256(text)}  manifest.json\n`);
    assert.equal((await verifyExport(directory)).sha256, sha256(text));

    writeFileSync(join(directory, "postgres.dump"), "changed");
    await assert.rejects(verifyExport(directory), /postgres.dump does not match/);
    writeFileSync(join(directory, "manifest.json"), text.replace("1.9.1", "1.9.2"));
    await assert.rejects(verifyExport(directory), /manifest.sha256/);
  });
});

test("a truncated archive is an error", async () => {
  await withExport(async (directory) => {
    truncateSync(join(directory, "convex.zip"), 100);
    await assert.rejects(buildManifest(directory, facts()), /not a ZIP archive/);
  });
});

test("the image records the engine that Compose runs", () => {
  const read = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), "utf8");
  const dockerfile = read("../backup.Dockerfile");
  const recorded = /AULORA_ENGINE_IMAGE=(\S+)/.exec(dockerfile)?.[1];
  assert.ok(recorded);
  assert.ok(dockerfile.includes(`FROM ${recorded} AS backend`));
  assert.ok(read("../../docker-compose.yml").includes(`image: ${recorded}`));
  assert.ok(read("../../docker-compose.coolify.yml").includes(`image: ${recorded}`));
});
