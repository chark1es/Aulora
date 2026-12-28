import { afterEach, describe, expect, it, vi } from "vitest";
import { api, internal } from "../convex/_generated/api";
import type { Id } from "../convex/_generated/dataModel";
import { FROZEN_MESSAGE } from "../convex/lib/freeze";
import { newTest, seedWorkspace } from "./helpers";

const token = "runner-token";
const MINUTE = 60_000;

afterEach(() => {
  delete process.env.BACKUP_TOKEN;
  vi.useRealTimers();
});

async function ownerTest() {
  const t = newTest();
  await seedWorkspace(t, {
    ownerId: "owner-1",
    members: [{ userId: "owner-1" }, { userId: "user-2" }],
  });
  return {
    t,
    asOwner: t.withIdentity({ subject: "owner-1" }),
    asUser: t.withIdentity({ subject: "user-2" }),
  };
}

/** A server whose runner has just checked in, on a clock the test moves. */
async function runnerTest() {
  vi.useFakeTimers();
  process.env.BACKUP_TOKEN = token;
  const test = await ownerTest();
  await test.t.mutation(api.backups.checkIn, { token, running: null });
  return {
    ...test,
    request: () => test.asOwner.mutation(api.backups.request, {}),
    poll: () => test.t.query(api.backups.poll, { token }),
    claim: () => test.t.mutation(api.backups.claim, { token }),
    checkIn: (running: Id<"backups"> | null) =>
      test.t.mutation(api.backups.checkIn, { token, running }),
    rows: () => test.asOwner.query(api.backups.list, {}),
    /** Moves the clock and runs the jobs that come due. */
    pass: async (ms: number) => {
      vi.advanceTimersByTime(ms);
      await test.t.finishInProgressScheduledFunctions();
    },
  };
}

describe("a requested backup", () => {
  it("goes from waiting to running to done on one row", async () => {
    const { t, asOwner, request, poll, claim, rows } = await runnerTest();
    expect(await poll()).toEqual({ frozen: false, requested: false, nightly: true });
    const id = await request();
    expect(await poll()).toEqual({ frozen: false, requested: true, nightly: true });
    expect((await asOwner.query(api.backups.status, {})).request).toMatchObject({
      _id: id,
      status: "requested",
    });
    expect(await claim()).toBe(id);
    expect(await poll()).toEqual({ frozen: false, requested: false, nightly: true });
    expect(await rows()).toMatchObject([{ id, status: "running" }]);
    await t.mutation(api.backups.record, {
      token,
      status: "succeeded",
      startedAt: Date.now(),
      trigger: "manual",
      requestId: id,
    });
    expect(await rows()).toMatchObject([{ id, status: "succeeded" }]);
    expect((await asOwner.query(api.backups.status, {})).request).toBeNull();
  });

  it("shows the reason of a failure", async () => {
    const { t, asOwner, request, claim, rows } = await runnerTest();
    const id = await request();
    await claim();
    const message = "cannot write to /backup";
    const failure = { token, status: "failed", startedAt: Date.now(), message } as const;
    await t.mutation(api.backups.record, { ...failure, requestId: id });
    expect(await rows()).toMatchObject([{ id, status: "failed", message }]);
    expect((await asOwner.query(api.backups.status, {})).problem).toMatchObject({ message });
  });

  it("is one backup, however often the button is clicked", async () => {
    const { request, claim, rows } = await runnerTest();
    const ids = [await request(), await request()];
    await claim();
    ids.push(await request());
    expect(new Set(ids).size).toBe(1);
    expect(await rows()).toHaveLength(1);
  });

  it("answers several requests left by an older server with one backup", async () => {
    const { t, claim, poll, rows } = await runnerTest();
    const now = Date.now();
    await t.run(async (ctx) => {
      for (const age of [48 * 60 * MINUTE, 2 * MINUTE, MINUTE]) {
        const startedAt = now - age;
        await ctx.db.insert("backups", { trigger: "manual", status: "requested", startedAt });
      }
    });
    const id = await claim();
    const [newest, replaced, expired] = await rows();
    expect(newest).toMatchObject({ id, status: "running" });
    expect(replaced?.message).toContain("a newer request replaced");
    expect(expired?.message).toContain("Expired");
    expect((await poll()).requested).toBe(false);
  });

  it("is refused while no runner takes requests", async () => {
    vi.useFakeTimers();
    process.env.BACKUP_TOKEN = token;
    const { asOwner } = await ownerTest();
    const request = () => asOwner.mutation(api.backups.request, {});
    // An older runner reports results but never checks in.
    await asOwner.mutation(api.backups.record, { token, status: "succeeded", startedAt: 1 });
    await expect(request()).rejects.toThrow("No backup runner takes requests");
    await asOwner.mutation(api.backups.checkIn, { token, running: null });
    vi.advanceTimersByTime(16 * MINUTE);
    await expect(request()).rejects.toThrow("has stopped reporting");
    expect(await asOwner.query(api.backups.list, {})).toHaveLength(1);
  });

  it("expires when the runner disappears before taking it", async () => {
    const { request, rows, pass } = await runnerTest();
    await request();
    await pass(15 * MINUTE + 1);
    expect(await rows()).toMatchObject([{ status: "failed" }]);
    expect((await rows())[0]?.message).toContain("no backup runner picked this request up");
  });

  it("stays open while the runner is busy with another backup", async () => {
    const { request, claim, checkIn, rows, pass } = await runnerTest();
    const id = await request();
    for (let passed = 0; passed < 60; passed += 5) {
      await pass(5 * MINUTE);
      await checkIn(null);
    }
    expect(await rows()).toMatchObject([{ status: "requested" }]);
    expect(await claim()).toBe(id);
  });

  it("ends when the runner restarts or dies during the backup", async () => {
    const { request, claim, checkIn, rows, pass } = await runnerTest();
    const id = await request();
    await claim();
    await checkIn(id);
    expect(await rows()).toMatchObject([{ status: "running" }]);
    // A restarted runner starts with nothing to do.
    await checkIn(null);
    expect((await rows())[0]?.message).toContain("stopped before this backup finished");
    await request();
    await claim();
    await pass(16 * MINUTE);
    expect((await rows()).map((row) => row.status)).toEqual(["failed", "failed"]);
  });

  it("is refused on a frozen server and taken after a rollback", async () => {
    const { t, request, poll, claim, checkIn } = await runnerTest();
    const id = await request();
    await t.mutation(internal.bridge.drain, {});
    await t.mutation(internal.bridge.freeze, {});
    await expect(request()).rejects.toThrow(FROZEN_MESSAGE);
    expect(await poll()).toEqual({ frozen: true, requested: false, nightly: true });
    await expect(claim()).rejects.toThrow(FROZEN_MESSAGE);
    await t.mutation(internal.bridge.unfreeze, {});
    await checkIn(null);
    expect(await claim()).toBe(id);
  });

  it("only answers a runner with the right token", async () => {
    const { t } = await runnerTest();
    const wrong = { token: "wrong" };
    await expect(t.query(api.backups.poll, wrong)).rejects.toThrow("Invalid backup token");
    await expect(t.mutation(api.backups.claim, wrong)).rejects.toThrow("Invalid backup token");
    await expect(t.mutation(api.backups.checkIn, { ...wrong, running: null })).rejects.toThrow(
      "Invalid backup token",
    );
  });

  it("expires in the nightly pass if nothing else looked at it", async () => {
    const { t, asOwner } = await ownerTest();
    await t.run(async (ctx) => {
      await ctx.db.insert("backups", { trigger: "manual", status: "requested", startedAt: 1 });
    });
    await t.mutation(internal.backups.nightly, {});
    expect(await asOwner.query(api.backups.list, {})).toMatchObject([{ status: "failed" }]);
  });
});

describe("nightly backups turned off", () => {
  const off = async (asOwner: Awaited<ReturnType<typeof ownerTest>>["asOwner"]) =>
    (await asOwner.query(api.instance.overview, {})).backups.off;

  it("tells the runner, the owner and since when, and takes requests", async () => {
    const { asOwner, t, poll, request, claim } = await runnerTest();
    expect(await off(asOwner)).toBeNull();
    const saved = await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    const since = saved.backupsChangedAt;
    // The page shows the moment of the change itself, as the audit log has it.
    const audit = await t.run(async (ctx) => await ctx.db.query("auditLog").order("desc").first());
    expect(audit).toMatchObject({ action: "instance.backups.update", at: since });
    vi.advanceTimersByTime(MINUTE);
    expect(await poll()).toMatchObject({ nightly: false });
    expect(await off(asOwner)).toEqual({ since, confirmed: true, lastSuccessAt: null });
    // Saving it again doesn't move the date.
    await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    expect(await off(asOwner)).toMatchObject({ since });
    await t.mutation(api.backups.checkIn, { token, running: null, skipped: true });
    const { runner: skipping } = await asOwner.query(api.backups.status, {});
    expect(skipping.skippedAt).toBe(skipping.seenAt);
    // Later check-ins don't move the date of the skipped backup.
    vi.advanceTimersByTime(MINUTE);
    await t.mutation(api.backups.checkIn, { token, running: null });
    const { runner: later } = await asOwner.query(api.backups.status, {});
    expect(later.skippedAt).toBe(skipping.skippedAt);
    expect(later.seenAt).toBeGreaterThan(skipping.seenAt ?? 0);
    const id = await request();
    expect(await claim()).toBe(id);
    await asOwner.mutation(api.instance.updateBackups, { enabled: true });
    expect(await poll()).toMatchObject({ nightly: true });
    expect(await off(asOwner)).toBeNull();
  });

  it("asks owners to confirm a setting the runner used to ignore", async () => {
    const { t, asOwner } = await ownerTest();
    const lastNight = Date.UTC(2026, 2, 1, 3);
    const lastSuccessAt = Date.UTC(2026, 10, 2, 3);
    await t.run(async (ctx) => {
      await ctx.db.insert("instanceSettings", {
        storageQuotaBytes: 0,
        maxUploadBytes: 1024,
        pushRelayEnabled: false,
        backupsEnabled: false,
      });
      const rows = [
        { status: "requested", startedAt: lastNight },
        { status: "succeeded", startedAt: lastSuccessAt },
      ] as const;
      for (const row of rows) await ctx.db.insert("backups", { trigger: "cron", ...row });
    });
    const expected = { since: lastNight, lastSuccessAt };
    expect(await off(asOwner)).toEqual({ ...expected, confirmed: false });
    await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    expect(await off(asOwner)).toEqual({ ...expected, confirmed: true });
  });

  it("reports no missed night from the time they were off", async () => {
    vi.useFakeTimers();
    process.env.BACKUP_TOKEN = token;
    const { t, asOwner } = await ownerTest();
    const day = 24 * 60 * MINUTE;
    const problem = async () => (await asOwner.query(api.backups.status, {})).problem;
    // Turned off after the server's intent and before the runner's hour.
    await t.mutation(internal.backups.nightly, {});
    await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    vi.advanceTimersByTime(day);
    await asOwner.mutation(api.instance.updateBackups, { enabled: true });
    vi.advanceTimersByTime(MINUTE);
    await t.mutation(internal.backups.nightly, {});
    expect(await problem()).toBeNull();
    vi.advanceTimersByTime(day);
    await t.mutation(internal.backups.nightly, {});
    expect(await problem()).toMatchObject({ kind: "missed" });
  });
});

describe("backups.request", () => {
  it("queues a manual run for the owner and lists it", async () => {
    process.env.BACKUP_TOKEN = token;
    const { t, asOwner } = await ownerTest();
    await t.mutation(api.backups.checkIn, { token, running: null });
    const id = await asOwner.mutation(api.backups.request, {});
    expect(typeof id).toBe("string");

    const rows = await asOwner.query(api.backups.list, {});
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ trigger: "manual", status: "requested" });
  });

  it("rejects a non-owner", async () => {
    const { asUser } = await ownerTest();
    await expect(asUser.mutation(api.backups.request, {})).rejects.toThrow("Instance admin only");
    await expect(asUser.query(api.backups.list, {})).rejects.toThrow("Instance admin only");
  });
});

describe("backups.record", () => {
  it("refuses when no token is configured or the token is wrong", async () => {
    const { t } = await ownerTest();
    await expect(
      t.mutation(api.backups.record, { token: "x", status: "succeeded", startedAt: 1 }),
    ).rejects.toThrow("Invalid backup token");

    process.env.BACKUP_TOKEN = "runner-token";
    await expect(
      t.mutation(api.backups.record, { token: "wrong", status: "succeeded", startedAt: 1 }),
    ).rejects.toThrow("Invalid backup token");
  });

  it("records a successful run for a valid token", async () => {
    process.env.BACKUP_TOKEN = "runner-token";
    const { t, asOwner } = await ownerTest();
    const result = await t.mutation(api.backups.record, {
      token: "runner-token",
      status: "succeeded",
      startedAt: 1,
      finishedAt: 2,
      sizeBytes: 4096,
      location: "backups/2026-09-26/",
      message: "export + dump uploaded",
    });
    expect(result.ok).toBe(true);

    const rows = await asOwner.query(api.backups.list, {});
    expect(rows[0]).toMatchObject({
      status: "succeeded",
      sizeBytes: 4096,
      location: "backups/2026-09-26/",
    });
  });
});

describe("backups.nightly", () => {
  it("records the nightly intent without presenting it as a backup run", async () => {
    process.env.BACKUP_TOKEN = "runner-token";
    const { t, asOwner } = await ownerTest();
    const id = await t.mutation(internal.backups.nightly, {});
    if (id === null) throw new Error("Expected a nightly intent");
    expect(await t.run((ctx) => ctx.db.get(id))).toMatchObject({
      trigger: "cron",
      status: "requested",
    });
    expect(await asOwner.query(api.backups.list, {})).toEqual([]);
    expect((await asOwner.query(api.backups.status, {})).lastRun).toBeNull();
    expect((await asOwner.query(api.instance.overview, {})).backups.lastRun).toBeNull();
  });

  it.each([{}, { BACKUP_TOKEN: "" }, { BACKUP_TOKEN: "   " }])(
    "skips nightly intents with configuration %j",
    async (configuration) => {
      Object.assign(process.env, configuration);
      const { t } = await ownerTest();
      expect(await t.mutation(internal.backups.nightly, {})).toBeNull();
      expect(await t.run((ctx) => ctx.db.query("backups").collect())).toEqual([]);
    },
  );

  it("does nothing once the owner disables backups", async () => {
    process.env.BACKUP_TOKEN = "runner-token";
    const { t, asOwner } = await ownerTest();
    await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    const result = await t.mutation(internal.backups.nightly, {});
    expect(result).toBeNull();
    expect(await asOwner.query(api.backups.list, {})).toHaveLength(0);
  });
});

describe("backup problems", () => {
  const HOUR = 60 * 60 * 1000;
  /** The cron's intent on a given night: 03:00 UTC. */
  const night = (day: number) => Date.UTC(2026, 10, day, 3);

  type Row = {
    trigger: "cron" | "manual";
    status: "requested" | "running" | "succeeded" | "failed";
    startedAt: number;
    message?: string;
  };
  const intent = (day: number): Row => ({
    trigger: "cron",
    status: "requested",
    startedAt: night(day),
  });
  const succeeded = (startedAt: number): Row => ({
    trigger: "cron",
    status: "succeeded",
    startedAt,
  });

  async function problemWith(rows: readonly Row[], enabled = true) {
    process.env.BACKUP_TOKEN = "runner-token";
    const { t, asOwner } = await ownerTest();
    if (!enabled) await asOwner.mutation(api.instance.updateBackups, { enabled: false });
    await t.run(async (ctx) => {
      for (const row of rows) await ctx.db.insert("backups", row);
    });
    const { problem } = await asOwner.query(api.backups.status, {});
    expect((await asOwner.query(api.instance.overview, {})).backups.problem).toEqual(problem);
    return problem;
  }

  it("reports a runner that never reported once a whole night has passed", async () => {
    expect(await problemWith([intent(1)])).toBeNull();
    expect(await problemWith([intent(1), intent(2)])).toEqual({ kind: "missed", since: night(1) });
  });

  it("reports a runner that stopped, from the first night without a result", async () => {
    const rows = [intent(1), succeeded(night(1)), intent(2), intent(3), intent(4)];
    expect(await problemWith(rows)).toEqual({ kind: "missed", since: night(2) });
  });

  // The runner's clock may put a run just before the intent of the same night.
  it.each([0, 1, 2, 3, 4, 12, 23])("accepts a runner that works at %i:00 UTC", async (hour) => {
    const run = (day: number) => night(day) + (hour - 3) * HOUR - 1;
    // Seen during the third night, while that night's backup is still running.
    const rows = [intent(1), succeeded(run(1)), intent(2), succeeded(run(2)), intent(3)];
    expect(await problemWith(rows)).toBeNull();
  });

  it("keeps a failure and its reason visible behind a manual request", async () => {
    const failed: Row = {
      trigger: "cron",
      status: "failed",
      startedAt: night(1),
      message: "cannot write to /backup",
    };
    const request: Row = { trigger: "manual", status: "requested", startedAt: night(1) + HOUR };
    const problem = { kind: "failed", since: night(1), message: "cannot write to /backup" };
    expect(await problemWith([intent(1), failed, request])).toEqual(problem);
    expect(await problemWith([failed, succeeded(night(1) + HOUR)])).toBeNull();
  });

  it("does not expect nightly runs while backups are off or no runner is set up", async () => {
    expect(await problemWith([intent(1), intent(2)], false)).toBeNull();
    const { t, asOwner } = await ownerTest();
    delete process.env.BACKUP_TOKEN;
    await t.run(async (ctx) => {
      for (const day of [1, 2]) await ctx.db.insert("backups", intent(day));
    });
    expect((await asOwner.query(api.backups.status, {})).problem).toBeNull();
  });
});

describe("backup history", () => {
  it("keeps runner results and manual requests visible behind old cron intents", async () => {
    const { t, asOwner } = await ownerTest();
    await t.run(async (ctx) => {
      const statuses = ["succeeded", "failed", "running", "requested"] as const;
      for (const [index, status] of statuses.entries()) {
        await ctx.db.insert("backups", {
          trigger: status === "requested" ? "manual" : "cron",
          status,
          startedAt: index,
        });
      }
      // Filter before applying the history limit so stale intents cannot hide results.
      for (let index = 0; index < 60; index++) {
        await ctx.db.insert("backups", {
          trigger: "cron",
          status: "requested",
          startedAt: index + 10,
        });
      }
    });
    const rows = await asOwner.query(api.backups.list, {});
    expect(rows.map((row) => row.status)).toEqual(["requested", "running", "failed", "succeeded"]);
    const latest = rows[0];
    if (latest === undefined) throw new Error("Expected backup history");
    expect(latest.trigger).toBe("manual");
    expect((await asOwner.query(api.backups.status, {})).lastRun?._id).toBe(latest.id);
    expect((await asOwner.query(api.instance.overview, {})).backups.lastRun?._id).toBe(latest.id);
  });
});
