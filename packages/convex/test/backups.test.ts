import { afterEach, describe, expect, it } from "vitest";
import { api, internal } from "../convex/_generated/api";
import { newTest, seedWorkspace } from "./helpers";

afterEach(() => {
  delete process.env.BACKUP_TOKEN;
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

describe("backups.request", () => {
  it("queues a manual run for the owner and lists it", async () => {
    const { asOwner } = await ownerTest();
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
