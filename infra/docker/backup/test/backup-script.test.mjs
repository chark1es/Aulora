import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");

test("both Compose files let the bootstrap give the volume to the runner", () => {
  const read = (file) => readFileSync(join(root, "infra/docker", file), "utf8");
  for (const file of ["docker-compose.yml", "docker-compose.coolify.yml"]) {
    const [, service] = /^ {2}backup:\n((?: {4}.*\n| *\n)+)/m.exec(read(file));
    assert.match(service, /^ {4}user: "0:0"$/m, file);
    assert.match(service, /^ {6}- backup-data:\/backup$/m, file);
    // Another entrypoint would run the backup itself as root.
    assert.doesNotMatch(service, /^ {4}(entrypoint|command):/m, file);
  }
  assert.match(
    read("backup/backup.Dockerfile"),
    /^ENTRYPOINT \["\/app\/backup\/bootstrap\.sh", "\/app\/backup\/entrypoint\.sh"\]$/m,
  );
});

test("a volume the runner cannot write to is reported by name", {
  skip: process.platform === "win32",
}, () => {
  const directory = mkdtempSync(join(tmpdir(), "aulora-backup-script-"));
  try {
    const bin = join(directory, "bin");
    mkdirSync(bin);
    const log = join(directory, "calls");
    for (const command of ["pg_dump", "bunx"]) {
      writeFileSync(
        join(bin, command),
        `#!/usr/bin/env bash\nprintf '%s\\n' "${command} $*" >> "$BACKUP_TEST_LOG"\n`,
        { mode: 0o755 },
      );
    }
    // A file where a directory should be refuses writes from every user, root included.
    const blocked = join(directory, "file");
    writeFileSync(blocked, "");
    const result = spawnSync("bash", [join(root, "infra/docker/backup/backup.sh"), "cron"], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH}`,
        BACKUP_TEST_LOG: log,
        BACKUP_DIR: join(blocked, "backup"),
        CONVEX_PROJECT_DIR: directory,
        BACKUP_PLAN: join(root, "infra/docker/backup/backup-plan.mjs"),
      },
    });
    assert.equal(result.status, 1);
    const calls = readFileSync(log, "utf8");
    assert.doesNotMatch(calls, /^pg_dump/m);
    assert.match(calls, /backups:record .*"status":"failed".*"message":"cannot write to /);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("backup shell includes uploaded files in its export", {
  skip: process.platform === "win32",
}, () => {
  const directory = mkdtempSync(join(tmpdir(), "aulora-backup-script-"));
  try {
    const bin = join(directory, "bin");
    mkdirSync(bin);
    for (const command of ["pg_dump", "bunx"]) {
      writeFileSync(
        join(bin, command),
        `#!/usr/bin/env node
const fs = require("node:fs");
const args = process.argv.slice(2);
fs.appendFileSync(process.env.BACKUP_TEST_LOG, args.join(" ") + "\\n");
if (args[0] === "convex" && args[1] === "export") {
  fs.writeFileSync(args[args.indexOf("--path") + 1], "test snapshot");
}
`,
        { mode: 0o755 },
      );
    }
    const log = join(directory, "calls");
    const result = spawnSync("bash", [join(root, "infra/docker/backup/backup.sh"), "manual"], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH}`,
        BACKUP_TEST_LOG: log,
        BACKUP_DIR: join(directory, "backup"),
        BACKUP_SKIP_UPLOAD: "1",
        CONVEX_PROJECT_DIR: directory,
        BACKUP_PLAN: join(root, "infra/docker/backup/backup-plan.mjs"),
      },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(readFileSync(log, "utf8"), /convex export --include-file-storage --path /);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test("storage keys never reach mc as arguments, where they could be options", {
  skip: process.platform === "win32",
}, () => {
  const read = (file) => readFileSync(join(root, "infra/docker", file), "utf8");
  for (const file of ["docker-compose.yml", "docker-compose.coolify.yml"]) {
    const given = read(file).match(/mc alias set .*/g);
    assert.deepEqual(given, ["mc alias set aulora http://minio:9000 >/dev/null 2>&1; do"], file);
  }
  const directory = mkdtempSync(join(tmpdir(), "aulora-backup-script-"));
  try {
    const bin = join(directory, "bin");
    mkdirSync(bin);
    const log = join(directory, "calls");
    const keys = join(directory, "keys");
    const stand = (command, script) =>
      writeFileSync(join(bin, command), `#!/usr/bin/env bash\n${script}\n`, { mode: 0o755 });
    stand("pg_dump", "exit 0");
    stand("bunx", "exit 0");
    stand("mc", 'echo "$*" >> "$MC_LOG"\nif [ "$1" = alias ]; then cat > "$MC_KEYS"; fi');
    const result = spawnSync("bash", [join(root, "infra/docker/backup/backup.sh"), "manual"], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH}`,
        MC_LOG: log,
        MC_KEYS: keys,
        BACKUP_DIR: join(directory, "backup"),
        CONVEX_PROJECT_DIR: directory,
        BACKUP_PLAN: join(root, "infra/docker/backup/backup-plan.mjs"),
        S3_ENDPOINT_URL: "http://storage.example.test",
        AWS_ACCESS_KEY_ID: "-synthetic-user",
        AWS_SECRET_ACCESS_KEY: "--synthetic-words",
      },
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.equal(readFileSync(keys, "utf8"), "-synthetic-user\n--synthetic-words\n");
    const calls = readFileSync(log, "utf8");
    assert.match(calls, /^alias set aulora http:\/\/storage\.example\.test$/m);
    assert.doesNotMatch(calls, /synthetic/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
