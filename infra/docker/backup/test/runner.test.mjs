import assert from "node:assert/strict";
import { createServer } from "node:http";
import { test } from "node:test";
import { connect, createRunner } from "../runner.mjs";

const MINUTE = 60_000;
const NIGHTLY = Date.UTC(2026, 10, 2, 3);

/** A runner on a clock the test moves, with a server that keeps one request. */
function setup({ at = NIGHTLY - 60 * MINUTE, takes = 10 * MINUTE, duringBackup, ...server } = {}) {
  const world = { now: at, requested: null, frozen: false, nightly: true };
  Object.assign(world, { runs: [], checkIns: [], logs: [] });
  let active = 0;
  const calls = {
    poll: async () => {
      const { frozen, nightly } = world;
      return { frozen, nightly, requested: !frozen && world.requested !== null };
    },
    claim: async () => {
      const id = world.requested;
      world.requested = null;
      // The server counts a claim as a check-in.
      world.checkIns.push({ at: world.now, running: null });
      return id;
    },
    checkIn: async (running, skipped) => {
      world.checkIns.push({ at: world.now, running, skipped });
    },
    ...server,
  };
  let tick = null;
  const runner = createRunner({
    now: () => world.now,
    hourUtc: "3",
    server: calls,
    every: (ms, work) => {
      tick = { ms, work };
      return () => {
        tick = null;
      };
    },
    backup: async (trigger, id) => {
      active++;
      assert.equal(active, 1, "two backups ran at once");
      world.runs.push({ trigger, id, at: world.now });
      duringBackup?.(world);
      for (let passed = tick.ms; passed <= takes; passed += tick.ms) {
        world.now += tick.ms;
        await tick.work();
      }
      active--;
    },
    log: (message) => world.logs.push(message),
  });
  /** Steps the loop until `until`, waiting as long as it asks for. */
  const advance = async (until) => {
    while (world.now < until) {
      // Not `+= await`: that would read the clock before the step moves it.
      const wait = await runner.step();
      world.now += Math.max(1, wait);
    }
  };
  return { world, runner, advance };
}

test("a request is run once, within a minute", async () => {
  const { world, advance } = setup();
  await advance(world.now + 2 * MINUTE);
  const requestedAt = world.now;
  world.requested = "request1";
  await advance(world.now + 20 * MINUTE);
  assert.equal(world.runs.length, 1);
  assert.deepEqual([world.runs[0].trigger, world.runs[0].id], ["manual", "request1"]);
  assert.ok(world.runs[0].at - requestedAt <= MINUTE);
});

test("a request made before the runner started is picked up", async () => {
  const { world, runner } = setup();
  world.requested = "request1";
  await runner.step();
  assert.equal(world.runs[0]?.id, "request1");
});

test("a request during the nightly backup waits for it", async () => {
  const duringBackup = (world) => {
    if (world.runs.length === 1) world.requested = "request1";
  };
  const { world, advance } = setup({ at: NIGHTLY - MINUTE, duringBackup });
  await advance(NIGHTLY + 30 * MINUTE);
  assert.deepEqual(
    world.runs.map((run) => run.trigger),
    ["cron", "manual"],
  );
  assert.equal(world.runs[0].at, NIGHTLY);
  assert.ok(world.runs[1].at >= NIGHTLY + 10 * MINUTE);
});

test("two steps at the same time never run two backups", async () => {
  const { world, runner } = setup({ at: NIGHTLY - MINUTE });
  world.now = NIGHTLY;
  world.requested = "request1";
  // On its own, the second step would find the request and run it next to the first.
  await Promise.all([runner.step(), runner.step()]);
  assert.deepEqual(
    world.runs.map((run) => run.trigger),
    ["cron"],
  );
  await runner.step();
  assert.equal(world.runs[1]?.id, "request1");
  assert.ok(world.runs[1].at >= NIGHTLY + 10 * MINUTE);
});

test("a requested backup only delays the nightly one", async () => {
  const { world, advance } = setup({ at: NIGHTLY - MINUTE });
  world.requested = "request1";
  await advance(NIGHTLY + 60 * MINUTE);
  assert.deepEqual(
    world.runs.map((run) => run.trigger),
    ["manual", "cron"],
  );
});

test("the server hears from the runner often enough, also during a backup", async () => {
  const { world, advance } = setup({ takes: 40 * MINUTE });
  await advance(world.now + 20 * MINUTE);
  world.requested = "request1";
  await advance(world.now + 45 * MINUTE);
  const times = world.checkIns.map((entry) => entry.at);
  const gaps = times.slice(1).map((time, index) => time - times[index]);
  // The server calls a runner silent after 15 minutes.
  assert.ok(Math.max(...gaps) <= 6 * MINUTE, String(gaps));
  assert.ok(world.checkIns.some((entry) => entry.running === "request1"));
  // This ends a request whose backup died without a report.
  const last = world.checkIns.findLastIndex((entry) => entry.running === "request1");
  assert.equal(world.checkIns[last + 1].running, null);
});

test("nightly backups go on with a server that doesn't know requests", async () => {
  const unknown = async () => {
    throw new Error("Could not find public function for 'backups:poll'.");
  };
  const { world, advance } = setup({ poll: unknown, claim: unknown, checkIn: unknown });
  await advance(NIGHTLY + 25 * 60 * MINUTE);
  assert.deepEqual(
    world.runs.map((run) => [run.trigger, run.at]),
    [
      ["cron", NIGHTLY],
      ["cron", NIGHTLY + 24 * 60 * MINUTE],
    ],
  );
  assert.equal(world.logs.length, 1);
});

test("nightly backups follow the setting without a restart, and requests still work", async () => {
  const day = 24 * 60 * MINUTE;
  const { world, advance } = setup();
  world.nightly = false;
  await advance(NIGHTLY + MINUTE);
  assert.deepEqual(world.runs, []);
  assert.deepEqual(
    world.checkIns.filter((entry) => entry.skipped).map((entry) => entry.at),
    [NIGHTLY],
  );
  assert.deepEqual(world.logs, [
    "nightly backups are off in Instance admin",
    "skipped this nightly backup, because they are off in Instance admin",
  ]);
  world.requested = "request1";
  await advance(NIGHTLY + 60 * MINUTE);
  world.nightly = true;
  await advance(NIGHTLY + day + 30 * MINUTE);
  assert.deepEqual(
    world.runs.map((run) => run.trigger),
    ["manual", "cron"],
  );
  assert.equal(world.runs[1].at, NIGHTLY + day);
});

test("a night is not skipped when the setting can't be read", async () => {
  let reachable = true;
  const { world, advance } = setup({
    poll: async () => {
      if (!reachable) throw new Error("fetch failed");
      return { frozen: false, requested: false, nightly: false };
    },
  });
  await advance(NIGHTLY - 10 * MINUTE);
  // The last answer was "off", but it may be out of date by now.
  reachable = false;
  await advance(NIGHTLY + 30 * MINUTE);
  assert.deepEqual(
    world.runs.map((run) => run.trigger),
    ["cron"],
  );
});

test("a frozen server is left alone, and the request is taken afterwards", async () => {
  const { world, advance } = setup();
  world.frozen = true;
  world.requested = "request1";
  await advance(world.now + 10 * MINUTE);
  assert.deepEqual([world.runs, world.checkIns], [[], []]);
  world.frozen = false;
  await advance(world.now + MINUTE);
  assert.equal(world.runs[0]?.id, "request1");
});

test("connect speaks Convex's HTTP API and never shows the token", async () => {
  const seen = [];
  const http = createServer(async (request, response) => {
    let text = "";
    for await (const chunk of request) text += chunk;
    seen.push({ url: request.url, body: JSON.parse(text) });
    const answers = {
      "backups:poll": { status: "success", value: { frozen: false, requested: true } },
      "backups:claim": { status: "error", errorMessage: "bad token secret-token\nat handler" },
    };
    response.end(JSON.stringify(new Map(Object.entries(answers)).get(seen.at(-1).body.path)));
  });
  await new Promise((resolve) => http.listen(0, "127.0.0.1", resolve));
  try {
    const server = connect(`http://127.0.0.1:${http.address().port}`, "secret-token");
    assert.deepEqual(await server.poll(), { frozen: false, requested: true });
    await assert.rejects(server.claim(), { message: "bad token (token)" });
  } finally {
    http.close();
  }
  assert.deepEqual(seen[0], {
    url: "/api/query",
    body: { path: "backups:poll", args: { token: "secret-token" }, format: "json" },
  });
  assert.equal(seen[1].url, "/api/mutation");
});
