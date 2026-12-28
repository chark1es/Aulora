/* eslint-disable security/detect-non-literal-fs-filename -- The operator names the export directory; file names inside it are fixed. */
// Operator command for the move to Aulora 2.0. Run it through the backup image:
//
//   docker compose --profile backups run --rm --no-deps backup bridge <command>
//
// docs/rust-redesign/bridge-export.md has the procedure and the export format.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { shareDone, timeLeft } from "./backfill-pace.mjs";
import { dbNameFor, timestamp } from "./backup-plan.mjs";
import {
  buildManifest,
  DATABASE_DUMP,
  ExportError,
  SNAPSHOT,
  verifyExport,
} from "./final-export.mjs";

const env = process.env;
const PROJECT = env.CONVEX_PROJECT_DIR ?? "/app/packages/convex";
const POLL_MS = Number(env.BRIDGE_POLL_MS ?? 5000);
const TIMEOUT_MS = Number(env.BRIDGE_DRAIN_TIMEOUT ?? 900) * 1000;
/** Jobs due sooner than this may finish first; later ones are held by the freeze. */
const DUE_SOON_MS = 5 * 60_000;
/** A page can be refused because somebody writes to the same rows at that moment. */
const MOST_REFUSALS = 5;
/** What the operator reads about each backfill. */
const ABOUT = new Map([
  ["memberRoles", "which roles each member has"],
  ["attachmentScopes", "to which channel the files of old messages belong"],
  ["memberCount", "how many members there are"],
  ["instanceCounters", "how many files, channels and devices there are"],
  ["ownerIds", "who the owners are"],
  ["ownerDeletions", "an owner's account whose deletion has begun"],
  ["setupMigrations", "one-time changes, which ./deploy.sh makes"],
  ["encryptionKey", "which encryption key is in use, which ./deploy.sh registers"],
]);
/** These go page by page. The server does one a minute, so this command runs them itself. */
const PAGED = new Set(["memberRoles", "attachmentScopes"]);
/** Wakes and emails. 2.0 doesn't need them, and a busy server never runs out of them. */
const DELIVERY = /^(notifications|email)(\.js)?:/;

function log(message) {
  console.log(`[bridge] ${message}`);
}

/** Runs a tool. Its stderr is shown: none of these commands receives a secret argument. */
function tool(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    maxBuffer: 1024 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
    ...options,
  });
  if (result.status !== 0) throw new Error(`${command} ${args[0]} failed`);
  return result.stdout;
}

function convex(...args) {
  return tool("bunx", ["convex", ...args], { cwd: PROJECT });
}

function call(name, args = {}) {
  const output = convex("run", name, JSON.stringify(args)).trim();
  return output.length === 0 ? null : JSON.parse(output);
}

/**
 * Every unfinished job and, once frozen, every refused one, from the newest to those made at
 * `since`. The engine keeps finished jobs for a week, and has to look through those too.
 */
function scanJobs({ hold = false, since } = {}) {
  const jobs = [];
  let cursor = null;
  let held = 0;
  let seen = 0;
  for (;;) {
    const page = call("bridge:scanJobs", { cursor, hold, since });
    jobs.push(...page.jobs);
    held += page.held;
    seen += page.seen;
    if (page.isDone) return { jobs, held };
    const kept = hold ? `, ${held} are kept` : "";
    log(`${seen.toLocaleString("en-US")} jobs of the last week looked through${kept}`);
    cursor = page.cursor;
  }
}

/** When the oldest of these was made. Whatever follows one of them is newer. */
function oldest(jobs, before) {
  return jobs.reduce((at, job) => Math.min(at, job.createdAt), before);
}

function unfinished(readiness) {
  return Object.entries(readiness.backfills)
    .filter(([, complete]) => complete !== true)
    .map(([key]) => key);
}

function described(key) {
  return `${key} (${ABOUT.get(key) ?? "a one-time change"})`;
}

/** Runs the next pages of one backfill, and returns whether it got any further. */
function drive(key, begun) {
  const place = call("bridge:driveBackfill", { key });
  const moved = place.done || place.processed !== begun.processed;
  begun.processed = place.processed;
  const share = shareDone(place);
  begun.share ??= share;
  const told = [`${place.processed.toLocaleString("en-US")} rows`];
  if (place.done) told.push("finished");
  else told.push(timeLeft(begun.share, share, Date.now() - begun.at));
  log(`backfill ${described(key)}: ${told.filter((text) => text !== "").join(", ")}`);
  return moved;
}

/** Whether the server is frozen with all backfills finished. It refuses the rest of an open one. */
function isFrozen(readiness) {
  if (readiness.freeze.phase !== "frozen") return false;
  const open = unfinished(readiness);
  if (open.length === 0) return true;
  throw new Error(
    `the server is frozen, so this can't be finished now: ${open.map(described).join(", ")}. ` +
      'Run "bridge unfreeze", and then "bridge prepare" again',
  );
}

/** Waits for every backfill, and gives up only if nothing has moved for a long time. */
async function finishBackfills() {
  const begun = new Map([...PAGED].map((key) => [key, { at: Date.now(), share: null }]));
  let movedAt = Date.now();
  let refusals = 0;
  for (;;) {
    const readiness = call("bridge:readiness");
    const waiting = unfinished(readiness);
    // Somebody can freeze it meanwhile.
    if (waiting.length === 0 || isFrozen(readiness)) return;
    let moved = false;
    for (const key of waiting.filter((name) => PAGED.has(name))) {
      try {
        moved = drive(key, begun.get(key)) || moved;
        refusals = 0;
      } catch (error) {
        refusals++;
        if (refusals >= MOST_REFUSALS) throw error;
        log("the server refused a page, which can happen while people write. Trying again");
      }
    }
    if (moved) {
      movedAt = Date.now();
      continue;
    }
    if (Date.now() - movedAt >= TIMEOUT_MS) {
      throw new Error(
        `nothing has moved for ${Math.round(TIMEOUT_MS / 60_000)} minutes. Unfinished: ` +
          `${waiting.map(described).join(", ")}. Read the engine's log. ` +
          "What is done stays done, so the command can be run again",
      );
    }
    log(`waiting for: ${waiting.map(described).join(", ")}`);
    await sleep(POLL_MS);
  }
}

/** Polls `check` until it returns nothing left to wait for. */
async function waitFor(what, check) {
  const deadline = Date.now() + TIMEOUT_MS;
  for (;;) {
    const waiting = check();
    if (waiting.length === 0) return;
    if (Date.now() >= deadline) {
      throw new Error(
        `${what} did not finish in time: ${[...new Set(waiting)].join(", ")}; ` +
          "run the command again to go on waiting",
      );
    }
    log(`waiting for ${what}: ${[...new Set(waiting)].join(", ")}`);
    await sleep(POLL_MS);
  }
}

function names(jobs) {
  return [...new Set(jobs.map((job) => job.name))].join(", ");
}

/**
 * Waits for the jobs that are due now, not for a moment without any: every
 * message starts one. A deletion continues in further jobs, so those count too,
 * but only until the time is up. New deliveries never count.
 */
async function finishDueJobs(drainingAt) {
  const due = (found) =>
    found.jobs.filter(
      (job) =>
        job.state === "inProgress" ||
        (job.state === "pending" && job.scheduledTime < Date.now() + DUE_SOON_MS),
    );
  const begun = due(scanJobs());
  const first = new Set(begun.map((job) => job.id));
  const since = oldest(begun, drainingAt);
  const deadline = Date.now() + TIMEOUT_MS;
  for (;;) {
    const jobs = due(scanJobs({ since })).filter(
      (job) => first.has(job.id) || !DELIVERY.test(job.name),
    );
    if (jobs.length === 0) return;
    if (Date.now() >= deadline) {
      const stuck = jobs.filter((job) => first.has(job.id));
      if (stuck.length > 0) throw new Error(`jobs did not finish in time: ${names(stuck)}`);
      log(`WARNING: new jobs keep coming, so these will be held unfinished: ${names(jobs)}`);
      return;
    }
    log(`waiting for ${jobs.length} jobs: ${names(jobs)}`);
    await sleep(POLL_MS);
  }
}

const isRunning = (job) => job.state === "inProgress";

/** Stops scheduled actions from starting, then waits for the ones already running. */
async function finishRunningJobs() {
  call("bridge:pauseJobs");
  const begun = scanJobs().jobs.filter(isRunning);
  if (begun.length === 0) return;
  const first = new Set(begun.map((job) => job.id));
  const since = oldest(begun, Date.now());
  await waitFor("running jobs", () =>
    scanJobs({ since })
      .jobs.filter((job) => isRunning(job) && first.has(job.id))
      .map((job) => job.name),
  );
}

/**
 * Keeps every remaining job of a frozen server for a rollback. After one way through all of
 * them, only entries from after the pause can still hold one: a job that was due meanwhile
 * has moved to a new entry. One that was running stays where it was, so then all are looked
 * at again. A job can move behind one scan's back, but not behind two.
 */
async function holdJobs() {
  const pausedAt = call("bridge:readiness").freeze.jobsPausedAt ?? undefined;
  let since;
  let held = 0;
  let quiet = 0;
  let movedAt = Date.now();
  while (quiet < 2) {
    const found = scanJobs({ hold: true, since });
    const running = found.jobs.filter(isRunning);
    held += found.held;
    if (found.held > 0) movedAt = Date.now();
    if (running.length === 0) since = pausedAt;
    quiet = found.held + running.length === 0 ? quiet + 1 : 0;
    if (quiet > 0) continue;
    if (Date.now() - movedAt >= TIMEOUT_MS) {
      throw new Error(
        `jobs did not finish in time: ${names(running)}; run the command again to go on waiting`,
      );
    }
    const rest = running.length === 0 ? "" : `. Still running: ${names(running)}`;
    log(`${held} waiting jobs are kept${rest}`);
    await sleep(POLL_MS);
  }
}

function status() {
  const readiness = call("bridge:readiness");
  const jobs = scanJobs().jobs.filter((job) => job.state !== "failed");
  log(`server ${readiness.version}, phase ${readiness.freeze.phase}`);
  const rows = new Map(readiness.migrations.progress.map((row) => [row.key, row.processed]));
  for (const [key, complete] of Object.entries(readiness.backfills)) {
    const read = rows.has(key) ? ` (${rows.get(key)} rows)` : "";
    log(`backfill ${key}: ${complete ? "finished" : "NOT finished"}${read}`);
  }
  log(`${jobs.length} scheduled jobs`);
}

async function prepare() {
  if (isFrozen(call("bridge:readiness"))) {
    log("the server is frozen, and every backfill had finished before. Nothing is left to do");
    return;
  }
  call("maintenance:backfillMemberCount");
  call("maintenance:backfillInstanceCounters");
  await finishBackfills();
  log("every backfill has finished");
}

function drain() {
  const open = unfinished(call("bridge:readiness"));
  if (open.length > 0) {
    throw new Error(`run "bridge prepare" first; unfinished: ${open.join(", ")}`);
  }
  const { phase } = call("bridge:drain");
  if (phase === "frozen") log("the server is frozen already. Nothing was changed");
  else log(`phase ${phase}; queued messages are still accepted, calls are not`);
}

async function freeze() {
  const { freeze: state } = call("bridge:readiness");
  if (state.phase === "open") throw new Error('run "bridge drain" first');
  if (state.phase === "draining") {
    while (call("bridge:endCalls").remaining) log("ending calls");
    log("people can still write. Work that has begun may finish first");
    // After a pause that was cut short, due jobs are only waiting for the freeze.
    if ((state.jobsPausedAt ?? null) === null) await finishDueJobs(state.drainingAt);
    await finishRunningJobs();
    call("bridge:freeze");
  }
  log("nobody can write any more. The jobs that wait are kept, in case you go back");
  await holdJobs();
  log("the server is frozen: reads continue, and changes are refused");
  log("this includes changes from requests that were already running");
}

/** Sets or clears the version that sends 1.x clients to the update screen. */
function gate(version) {
  if (version === "off") {
    convex("env", "remove", "AULORA_MIN_CLIENT_VERSION");
  } else if (/^\d+\.\d+\.\d+$/.test(version ?? "")) {
    convex("env", "set", "AULORA_MIN_CLIENT_VERSION", version);
  } else {
    throw new Error("usage: bridge gate <version|off>, for example bridge gate 2.0.0");
  }
  const { minClientVersion } = call("server:publicConfig").clientVersion;
  const expected = version === "off" ? null : version;
  if (minClientVersion !== expected) {
    throw new Error(
      `clients still see minimum ${minClientVersion}; remove the saved value in Instance settings`,
    );
  }
  log(`minimum client version: ${minClientVersion ?? "none"}`);
}

async function engineVersion() {
  const response = await fetch(`${env.CONVEX_SELF_HOSTED_URL}/version`, {
    signal: AbortSignal.timeout(10_000),
  });
  if (!response.ok) throw new Error("the engine did not report its version");
  return (await response.text()).trim();
}

async function sourceFacts(readiness) {
  const project = JSON.parse(readFileSync(join(PROJECT, "package.json"), "utf8"));
  const recorded = ["@convex-dev/better-auth", "better-auth", "convex"];
  const revision = /^[0-9a-f]{40}$/.test(env.AULORA_SOURCE_REVISION ?? "")
    ? env.AULORA_SOURCE_REVISION
    : null;
  return {
    version: readiness.version,
    imageVersion: project.version,
    revision,
    released: revision !== null && env.AULORA_SOURCE_VERSION === readiness.version,
    allowUnreleased: env.BRIDGE_ALLOW_UNRELEASED === "1",
    engine: env.AULORA_ENGINE_IMAGE,
    engineReported: await engineVersion(),
    dependencies: Object.fromEntries(
      Object.entries(project.dependencies).filter(([name]) => recorded.includes(name)),
    ),
  };
}

/**
 * Counts the uploads bucket for the operator's records. The snapshot already
 * carries every object, so an unreachable or unused store is not an error.
 */
function objectStore() {
  const bucket = env.S3_STORAGE_FILES_BUCKET ?? "convex-user-files";
  if (!env.S3_ENDPOINT_URL || !env.AWS_ACCESS_KEY_ID) return null;
  try {
    // `mc` reads credentials from the environment, not from its arguments.
    const url = new URL(env.S3_ENDPOINT_URL);
    url.username = encodeURIComponent(env.AWS_ACCESS_KEY_ID);
    url.password = encodeURIComponent(env.AWS_SECRET_ACCESS_KEY ?? "");
    const listing = tool("mc", ["ls", "--recursive", "--json", `source/${bucket}`], {
      env: { ...env, MC_HOST_source: url.href.replace(/\/$/, "") },
    });
    const rows = listing
      .split("\n")
      .filter((line) => line.length > 0)
      .map((line) => JSON.parse(line));
    return {
      bucket,
      objects: rows.length,
      bytes: rows.reduce((sum, row) => sum + (row.size ?? 0), 0),
    };
  } catch {
    log("could not list the uploads bucket; its inventory is left out");
    return null;
  }
}

function dumpDatabase(path) {
  const output = openSync(path, "w", 0o600);
  try {
    tool(
      "pg_dump",
      [
        "--format=custom",
        "-h",
        env.POSTGRES_HOST ?? "postgres",
        "-p",
        env.POSTGRES_PORT ?? "5432",
        "-U",
        env.POSTGRES_USER ?? "convex",
        dbNameFor(env.INSTANCE_NAME ?? "aulora"),
      ],
      {
        env: { ...env, PGPASSWORD: env.POSTGRES_PASSWORD ?? "" },
        stdio: ["ignore", output, "inherit"],
      },
    );
  } finally {
    closeSync(output);
  }
}

/**
 * One backup or export at a time on this volume, because the engine makes only one, too. It is
 * the lock of backup.sh, on the directory itself, and it ends with this process.
 */
function lockVolume(volume) {
  const lock = openSync(volume, "r");
  const flock = (...args) =>
    spawnSync("flock", [...args, "3"], { stdio: ["ignore", "inherit", "inherit", lock] });
  const { error, status: taken } = flock("-n");
  // Like backup.sh, it goes on without the tool.
  if (error !== undefined || taken === 0) return;
  log("waiting for a backup or an export that is still running");
  if (flock("-w", env.BACKUP_LOCK_WAIT ?? "21600").status !== 0) {
    throw new Error("another backup or export is still running");
  }
}

/** Makes the directory of this export, which nobody else may have made. */
function claimDirectory(createdAt) {
  const volume = env.BACKUP_DIR ?? "/backup";
  const parent = join(volume, "bridge");
  mkdirSync(parent, { recursive: true, mode: 0o700 });
  lockVolume(volume);
  const directory = join(parent, timestamp(createdAt));
  try {
    mkdirSync(directory, { mode: 0o700 });
  } catch (error) {
    if (error.code !== "EEXIST") throw error;
    throw new Error(`${directory} belongs to another export. Run "bridge export" again`);
  }
  return directory;
}

/** What the server says now, if the freeze that the export began with has held until now. */
function readinessDuring(begun) {
  const readiness = call("bridge:readiness");
  const { id, phase, frozenAt } = readiness.freeze;
  if (phase !== "frozen" || id !== begun.id || frozenAt !== begun.frozenAt) {
    throw new Error(
      "the server was unfrozen during the export, so its parts don't belong together and are " +
        'deleted. Freeze it, and run "bridge export" again',
    );
  }
  return readiness;
}

async function exportFinal() {
  const begun = call("bridge:readiness");
  if (begun.freeze.phase !== "frozen") throw new Error('run "bridge freeze" first');
  process.umask(0o077);
  const createdAt = Date.now();
  const directory = claimDirectory(createdAt);
  try {
    log("dumping the database");
    dumpDatabase(join(directory, DATABASE_DUMP));
    readinessDuring(begun.freeze);
    log("exporting the workspace and its files");
    convex("export", "--include-file-storage", "--path", join(directory, SNAPSHOT));
    log("checking every table and file");
    const manifest = await buildManifest(directory, {
      createdAt,
      readiness: readinessDuring(begun.freeze),
      source: await sourceFacts(begun),
      providers: call("server:publicConfig").auth.providers,
      jobs: scanJobs().jobs,
      objectStore: objectStore(),
      acceptMissing: env.BRIDGE_ACCEPT_MISSING === "1",
    });
    const text = `${JSON.stringify(manifest, null, 2)}\n`;
    const digest = createHash("sha256").update(text).digest("hex");
    // Only the manifest makes this an export, so this is the last look.
    readinessDuring(begun.freeze);
    writeFileSync(join(directory, "manifest.json"), text);
    writeFileSync(join(directory, "manifest.sha256"), `${digest}  manifest.json\n`);
    const { usersWithoutSignIn, membersWithoutUser } = manifest.identity;
    if (usersWithoutSignIn + membersWithoutUser > 0) {
      log(
        `WARNING: ${usersWithoutSignIn} users have no sign-in method and ` +
          `${membersWithoutUser} members have no user; a sign-up or deletion was cut short`,
      );
    }
    log(`export ready in ${directory}`);
    log(`manifest SHA-256: ${digest}`);
    log("Write the digest down. The 2.0 importer asks for it.");
  } catch (error) {
    // An export without a manifest is never valid and holds private data.
    rmSync(directory, { recursive: true, force: true });
    throw error;
  }
}

async function verify(directory) {
  if (directory === undefined) throw new Error("usage: bridge verify <directory>");
  const { sha256 } = await verifyExport(directory);
  log(`the export is complete; manifest SHA-256: ${sha256}`);
}

async function unfreeze() {
  // Repeats the hold, in case `bridge freeze` stopped before it was done.
  if (call("bridge:readiness").freeze.phase === "frozen") await holdJobs();
  let restored = 0;
  for (;;) {
    const result = call("bridge:unfreeze");
    restored += result.restored;
    if (!result.remaining) break;
  }
  log(`the server accepts writes again; ${restored} held jobs restored`);
}

const COMMANDS = new Map([
  ["status", status],
  ["prepare", prepare],
  ["drain", drain],
  ["freeze", freeze],
  ["gate", gate],
  ["export", exportFinal],
  ["verify", verify],
  ["unfreeze", unfreeze],
]);

const [name, argument] = process.argv.slice(2);
const command = COMMANDS.get(name);
if (command === undefined) {
  console.error(`usage: bridge <${[...COMMANDS.keys()].join("|")}>`);
  process.exitCode = 2;
} else {
  try {
    await command(argument);
  } catch (error) {
    const problems = error instanceof ExportError ? error.problems : [error.message];
    for (const problem of problems) console.error(`[bridge] ERROR: ${problem}`);
    process.exitCode = 1;
  }
}
