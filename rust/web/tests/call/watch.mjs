// Watches the trial from a thread of its own. The limits in `trial.mjs` need the driver's
// clock, so they say nothing when the driver itself stands still. This one names the check,
// says what the computer was doing, and ends the trial, so that the job doesn't wait for its
// own limit without a word.
import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, writeSync } from "node:fs";
import { Session } from "node:inspector";
import { freemem, loadavg, totalmem } from "node:os";
import { join } from "node:path";
import { parentPort, workerData } from "node:worker_threads";

/** The driver says every second that it is there. After this it doesn't any more. */
const STILL = 45_000;
/** One round of a check with everything after it, such as another browser. */
const ROUND = 300_000;

let heard = Date.now();
let check = null;
let began = 0;
let doing = "";

parentPort.on("message", (said) => {
  heard = Date.now();
  if ("doing" in said) doing = said.doing;
  if ("check" in said) [check, began, doing] = [said.check, heard, ""];
});

/** Where the driver is, if it runs at all. One that waits for the system doesn't answer. */
function place() {
  return new Promise((done) => {
    setTimeout(() => done("it doesn't answer, so it waits for the system or has no processor"), 3_000);
    const session = new Session();
    session.connectToMainThread();
    session.on("Debugger.paused", ({ params }) =>
      done(params.callFrames.map((at) => `${at.functionName || "?"} ${at.url}:${at.location.lineNumber + 1}`).join("\n")),
    );
    session.post("Debugger.enable");
    session.post("Debugger.pause");
  });
}

function computer() {
  const mega = (bytes) => Math.round(bytes / 1_048_576);
  const { stdout } = spawnSync("ps", ["-Ao", "pid,ppid,stat,pcpu,rss,etime,comm"], {
    encoding: "utf8",
    timeout: 5_000,
  });
  const [head, ...all] = (stdout ?? "").trim().split("\n");
  const busy = (line) => Number(line.trim().split(/\s+/)[3]);
  const large = (line) => Number(line.trim().split(/\s+/)[4]);
  const shown = new Set([
    ...all.toSorted((one, two) => busy(two) - busy(one)).slice(0, 12),
    ...all.toSorted((one, two) => large(two) - large(one)).slice(0, 8),
  ]);
  return [
    `free are ${mega(freemem())} of ${mega(totalmem())} MB, and the load is ${loadavg().map((each) => each.toFixed(1)).join(", ")}`,
    head,
    ...shown,
  ].join("\n");
}

const timer = setInterval(async () => {
  const now = Date.now();
  const still = now - heard > STILL;
  if (!check || (!still && now - began < ROUND)) return;
  clearInterval(timer);
  const seconds = Math.round((now - began) / 1000);
  const what = still
    ? `${check}: the driver itself stands still, ${seconds} s after the check began`
    : `${check}: not over after ${seconds} s`;
  const tell = (text) => {
    appendFileSync(join(workerData.results, "stands-still.txt"), `${text}\n`);
    // `console` goes through the thread that stands still.
    writeSync(1, `${text}\n`);
  };
  // If nobody reads what is said here, saying it never ends either.
  spawn("sh", ["-c", `sleep 20; kill -9 ${process.pid}`], { detached: true, stdio: "ignore" }).unref();
  try {
    tell(`${new Date().toISOString()} ${what}\nThe last it did: ${doing || "nothing yet"}`);
    if (process.env.GITHUB_STEP_SUMMARY) {
      appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### ${workerData.browsers}\n\n${what}\n`);
    }
    tell(computer());
    tell(`The driver is at:\n${await place()}`);
  } finally {
    // Only the driver can end the trial in order. The runner takes away what is left.
    process.kill(process.pid, "SIGKILL");
  }
}, 1_000);
