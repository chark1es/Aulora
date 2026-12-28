// The backup runner's loop: one backup every night, and one for each request
// from Instance admin. Backups run here one after another, never side by side.
// (backup.sh also locks the volume, for one-off containers.)
//
// Twice a minute it asks the server whether someone requested a backup. A server
// from before requests doesn't know the question. The nightly backup then works as
// it always did: only a clear "off" stops it, because a backup too many is better
// than one missing.

import { spawn } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { nextRunAt } from "./backup-plan.mjs";

const POLL_MS = 30_000;
const CHECK_IN_MS = 5 * 60_000;

/**
 * @param now      the time in milliseconds
 * @param hourUtc  the hour of the nightly backup
 * @param server   poll(), claim() and checkIn(runningId, skipped), which may reject
 * @param backup   runs one backup: (trigger, requestId) => Promise
 * @param every    calls a function repeatedly and returns a stop function
 */
export function createRunner({ now, hourUtc, server, backup, every, log }) {
  let nightlyAt = nextRunAt(now(), hourUtc);
  let checkedInAt = Number.NEGATIVE_INFINITY;
  let problem = null;
  let nightlyOn = true;

  async function checkIn(running, skipped = false) {
    try {
      await server.checkIn(running, skipped);
      checkedInAt = now();
    } catch {
      // The next poll tries again.
    }
  }

  async function run(trigger, id) {
    const stop = every(CHECK_IN_MS, () => checkIn(id));
    try {
      await backup(trigger, id);
    } finally {
      stop();
    }
    // Also ends a request whose backup died without a report.
    await checkIn(null);
  }

  /** Asks the server and logs when nightly backups were turned on or off. */
  async function poll() {
    const answer = await server.poll();
    const on = answer.nightly !== false;
    if (on !== nightlyOn) log(`nightly backups are ${on ? "on again" : "off"} in Instance admin`);
    nightlyOn = on;
    return answer;
  }

  /** Asks again for each night, and makes the backup if there is no answer. */
  async function runNightly() {
    const off = await poll().then(
      (answer) => answer.nightly === false,
      () => false,
    );
    if (off) {
      log("skipped this nightly backup, because they are off in Instance admin");
      await checkIn(null, true);
    } else {
      await run("cron", null);
    }
  }

  /** The id of a request to run now, or null. */
  async function nextRequest() {
    try {
      const { frozen, requested } = await poll();
      if (problem !== null) log("the server answers again");
      problem = null;
      if (frozen) return null;
      if (now() - checkedInAt >= CHECK_IN_MS) await checkIn(null);
      return requested ? await server.claim() : null;
    } catch (error) {
      if (problem === null) {
        log(`can't take backup requests from this server; nightly backups go on: ${error.message}`);
      }
      problem = error.message;
      return null;
    }
  }

  async function doWhatIsDue() {
    if (now() >= nightlyAt) {
      nightlyAt = nextRunAt(now(), hourUtc);
      await runNightly();
    } else {
      const id = await nextRequest();
      if (id !== null) await run("manual", id);
    }
    return Math.min(POLL_MS, Math.max(0, nightlyAt - now()));
  }

  let current = null;
  return {
    /**
     * Does what is due and returns how long to wait before the next step. A call
     * during a step joins it, so two backups can't run at once, whoever calls.
     */
    step() {
      current ??= doWhatIsDue().finally(() => {
        current = null;
      });
      return current;
    },
  };
}

/** The runner's three calls, over Convex's HTTP API: starting its CLI costs far more. */
export function connect(url, token) {
  const call = async (kind, name, args = {}) => {
    // The address of the server's own engine, from the operator's Compose file.
    // nosemgrep: rules_lgpl_javascript_ssrf_rule-node-ssrf
    const response = await fetch(`${url}/api/${kind}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ path: `backups:${name}`, args: { token, ...args }, format: "json" }),
      signal: AbortSignal.timeout(15_000),
    });
    const body = await response.json();
    if (body.status !== "success") {
      const [reason] = String(body.errorMessage ?? `HTTP ${response.status}`).split("\n");
      throw new Error(reason.replaceAll(token, "(token)"));
    }
    return body.value;
  };
  return {
    poll: () => call("query", "poll"),
    claim: () => call("mutation", "claim"),
    checkIn: (running, skipped) => call("mutation", "checkIn", { running, skipped }),
  };
}

function startBackup(trigger, requestId, log) {
  return new Promise((resolve) => {
    const child = spawn(new URL("./backup.sh", import.meta.url).pathname, [trigger], {
      stdio: "inherit",
      env: { ...process.env, BACKUP_REQUEST_ID: requestId ?? "" },
    });
    child.on("error", (error) => {
      log(`the ${trigger} backup could not start: ${error.message}`);
      resolve();
    });
    child.on("close", (status) => {
      if (status !== 0) log(`the ${trigger} backup FAILED; the reason is above`);
      resolve();
    });
  });
}

async function main(env) {
  const log = (message) => console.log(`[backup] ${message}`);
  // As process 1 in the container, Node would otherwise ignore `docker stop`.
  for (const signal of ["SIGTERM", "SIGINT"]) process.on(signal, () => process.exit(0));
  const runner = createRunner({
    now: Date.now,
    hourUtc: env.BACKUP_HOUR_UTC,
    server: connect(env.CONVEX_SELF_HOSTED_URL, env.BACKUP_TOKEN),
    backup: (trigger, id) => startBackup(trigger, id, log),
    every: (ms, work) => {
      const timer = setInterval(work, ms);
      return () => clearInterval(timer);
    },
    log,
  });
  for (;;) await sleep(await runner.step());
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.env);
}
