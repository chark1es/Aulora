/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout or a temp fixture, joined from fixed names, never request data. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

// The step that creates Convex's database, with stand-ins for the Postgres
// tools. ../../backup/test/request-live.sh runs it against a real Postgres that
// starts slowly.

const SCRIPT = fileURLToPath(new URL("../../initdb/01-create-convex-db.sh", import.meta.url));
const skip = process.platform === "win32" ? "run these tests on Linux or macOS" : false;

/** Runs the script with a Postgres that is unreachable for the first `refused` checks. */
function createDatabase(t, { refused, waitSeconds = "60" }) {
  const dir = mkdtempSync(join(tmpdir(), "aulora-create-db-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const stub = (name, body) =>
    writeFileSync(join(dir, name), `#!/usr/bin/env bash\n${body}\n`, { mode: 0o755 });
  const calls = join(dir, "calls");
  const record = 'printf "%s %s\\n" "$(basename "$0")" "$*" >> "$CALLS"';
  stub("pg_isready", `${record}\n[ "$(grep -c '^pg_isready' "$CALLS")" -gt "$REFUSED" ] || exit 2`);
  stub("psql", record);
  stub("initdb", "exit 0");
  stub("pg_ctl", "exit 0");
  const result = spawnSync("bash", [SCRIPT], {
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${dir}:${process.env.PATH}`,
      TMPDIR: dir,
      CALLS: calls,
      REFUSED: String(refused),
      INSTANCE_NAME: "aulora-team",
      POSTGRES_USER: "convex",
      POSTGRES_WAIT_SECONDS: waitSeconds,
    },
  });
  const lines = existsSync(calls) ? readFileSync(calls, "utf8").trim().split("\n") : [];
  return { result, lines };
}

test("waits until Postgres answers over the network, then creates the database", { skip }, (t) => {
  const { result, lines } = createDatabase(t, { refused: 2 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.match(/waiting for Postgres at postgres:5432/g)?.length, 1);
  assert.match(result.stdout, /created database 'aulora_team'/);
  // The network, not the socket that the health check uses.
  for (const line of lines.slice(0, 3)) assert.match(line, /^pg_isready .*-h postgres -p 5432/);
  assert.match(lines[3], /^psql /);
  assert.match(lines.at(-1), /CREATE DATABASE "aulora_team"/);
});

test("doesn't mention waiting when Postgres already answers", { skip }, (t) => {
  const { result } = createDatabase(t, { refused: 0 });
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(result.stdout, /waiting/);
});

test("gives up after the limit and says where the reason is", { skip }, (t) => {
  const { result, lines } = createDatabase(t, { refused: 1000, waitSeconds: "1" });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /did not answer within 1 seconds.*docker compose logs postgres/);
  assert.ok(lines.every((line) => line.startsWith("pg_isready")), lines.join("\n"));
});
