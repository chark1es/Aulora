import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { isConnectivityError } from "@aulora/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api, internal } from "../convex/_generated/api";
import { FROZEN_MESSAGE } from "../convex/lib/freeze";
import {
  newTest,
  newTestWithAccounts,
  seedChannel,
  seedWorkspace,
  storeBlob,
  type Test,
} from "./helpers";

const KEY = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.useRealTimers();
});

async function workspace(t: Test = newTest()) {
  vi.stubEnv("AULORA_ENCRYPTION_KEY", KEY);
  await seedWorkspace(t, {
    ownerIds: ["owner-1"],
    members: [{ userId: "owner-1" }, { userId: "alice" }],
  });
  const channelId = await seedChannel(t);
  return { t, channelId, alice: t.withIdentity({ subject: "alice" }) };
}

async function freeze(t: Test) {
  await t.mutation(internal.bridge.drain, {});
  await t.mutation(internal.bridge.freeze, {});
}

async function pendingJobs(t: Test) {
  return (await t.query(internal.bridge.jobs, { cursor: null })).jobs;
}

describe("freeze", () => {
  it("accepts queued messages while draining but starts no call", async () => {
    const { t, channelId, alice } = await workspace();
    const voice = await seedChannel(t, { kind: "voice" });
    await t.mutation(internal.bridge.drain, {});
    await alice.mutation(api.messages.send, { channelId, body: "queued before the move" });
    await expect(
      alice.mutation(api.calls.start, { channelId: voice, kind: "voice", clientId: "client-0001" }),
    ).rejects.toThrow("Calls are paused");
    expect((await t.query(api.server.publicConfig, {})).bridge).toEqual({ phase: "draining" });
  });

  it("refuses writes, jobs and actions but keeps reads when frozen", async () => {
    const { t, channelId, alice } = await workspace();
    await alice.mutation(api.messages.send, { channelId, body: "before" });
    await freeze(t);
    await expect(alice.mutation(api.messages.send, { channelId, body: "after" })).rejects.toThrow(
      FROZEN_MESSAGE,
    );
    await expect(t.mutation(internal.presence.sweepStale, {})).rejects.toThrow(FROZEN_MESSAGE);
    await expect(t.action(internal.licenseActions.refresh, {})).rejects.toThrow(FROZEN_MESSAGE);
    const messages = await t.run(async (ctx) => await ctx.db.query("messages").take(10));
    expect(messages).toHaveLength(1);
    expect((await t.query(api.server.publicConfig, {})).bridge).toEqual({ phase: "frozen" });
  });

  it("keeps a refused send in the queue of released clients", () => {
    expect(isConnectivityError(new Error(FROZEN_MESSAGE))).toBe(true);
  });

  it("still advertises the minimum client version", async () => {
    vi.stubEnv("AULORA_MIN_CLIENT_VERSION", "2.0.0");
    const { t } = await workspace();
    await freeze(t);
    expect((await t.query(api.server.publicConfig, {})).clientVersion.minClientVersion).toBe(
      "2.0.0",
    );
    expect((await t.fetch("/.well-known/aulora.json")).status).toBe(200);
  });

  it("answers webhooks and bot tokens with a retryable status", async () => {
    const { t } = await workspace();
    await freeze(t);
    for (const path of ["/api/webhooks/id/token", "/bots/token"]) {
      const response = await t.fetch(path, { method: "POST", body: "{}" });
      expect(response.status).toBe(503);
      expect(response.headers.get("retry-after")).not.toBeNull();
    }
  });

  it("refuses sign-in but answers session checks", async () => {
    vi.stubEnv("SITE_URL", "https://chat.example.com");
    vi.stubEnv("CONVEX_SITE_URL", "https://chat.example.com");
    vi.stubEnv("BETTER_AUTH_SECRET", "synthetic-freeze-secret-for-tests-only");
    const { t } = await workspace(newTestWithAccounts());
    await freeze(t);
    const signIn = await t.fetch("/api/auth/sign-in/email", {
      method: "POST",
      headers: { "content-type": "application/json", origin: "https://chat.example.com" },
      body: "{}",
    });
    expect(signIn.status).toBe(503);
    expect((await t.fetch("/api/auth/get-session")).status).toBe(200);
  });

  it("serves a download while frozen", async () => {
    const { t } = await workspace();
    await freeze(t);
    // An invalid token reaches the handler (403) instead of the freeze (503).
    expect((await t.fetch("/files/download?token=invalid")).status).toBe(403);
  });

  it("requires a drain and no live call", async () => {
    const { t, alice } = await workspace();
    await expect(t.mutation(internal.bridge.freeze, {})).rejects.toThrow("Drain the server");
    const voice = await seedChannel(t, { kind: "voice" });
    await alice.mutation(api.calls.start, {
      channelId: voice,
      kind: "voice",
      clientId: "client-0001",
    });
    await t.mutation(internal.bridge.drain, {});
    await expect(t.mutation(internal.bridge.freeze, {})).rejects.toThrow("End every call");
    expect(await t.mutation(internal.bridge.endCalls, {})).toEqual({ ended: 1, remaining: false });
    expect((await t.mutation(internal.bridge.freeze, {})).phase).toBe("frozen");
  });

  it("holds a future job sealed and restores it on rollback", async () => {
    vi.useFakeTimers();
    const { t } = await workspace();
    const at = Date.now() + 60 * 60_000;
    await t.run(async (ctx) => {
      await ctx.scheduler.runAt(at, internal.email.sendJoinCode, {
        to: "guest@example.com",
        code: "SYNTHETIC-CODE",
        workspaceName: "Acme",
      });
    });
    await freeze(t);
    const [job] = await pendingJobs(t);
    expect(job?.scheduledTime).toBe(at);
    if (job === undefined) throw new Error("missing job");
    expect(await t.mutation(internal.bridge.holdJobs, { ids: [job.id] })).toEqual({ held: 1 });
    expect(await pendingJobs(t)).toEqual([]);
    const held = await t.run(async (ctx) => await ctx.db.query("bridgeHeldJobs").first());
    expect(held?.argsCiphertext).toMatch(/^aulora-sse-v1\./);
    expect(JSON.stringify(held)).not.toContain("SYNTHETIC-CODE");

    expect(await t.mutation(internal.bridge.unfreeze, {})).toMatchObject({ restored: 1 });
    const restored = await t.run(
      async (ctx) => await ctx.db.system.query("_scheduled_functions").order("desc").first(),
    );
    expect(restored).toMatchObject({ scheduledTime: at, state: { kind: "pending" } });
    expect(restored?.args[0]).toMatchObject({ code: "SYNTHETIC-CODE" });
    expect(await t.mutation(internal.bridge.unfreeze, {})).toMatchObject({
      restored: 0,
      remaining: false,
    });
  });

  it("finds the open jobs behind many pages of others in one scan", async () => {
    vi.useFakeTimers();
    const { t } = await workspace();
    // More than two pages.
    await t.run(async (ctx) => {
      await ctx.scheduler.runAfter(60 * 60_000, internal.typing.purgeExpired, {});
      for (let index = 0; index < 450; index++) {
        const id = await ctx.scheduler.runAfter(60_000, internal.presence.sweepStale, {});
        if (index % 100 !== 0) await ctx.scheduler.cancel(id);
      }
    });
    const first = await t.query(internal.bridge.jobs, { cursor: null });
    expect(first.isDone).toBe(false);
    const { jobs, isDone } = await t.action(internal.bridge.scanJobs, { cursor: null });
    expect(isDone).toBe(true);
    expect(new Set(jobs.map((job) => job.id)).size).toBe(6);
    expect(jobs).toHaveLength(6);
  });

  it("keeps jobs while it looks through the pages, and stops at old ones", async () => {
    vi.useFakeTimers();
    const { t } = await workspace();
    const sweep = internal.presence.sweepStale;
    await t.run(async (ctx) => {
      for (let index = 0; index < 250; index++) await ctx.scheduler.runAfter(60_000, sweep, {});
    });
    vi.advanceTimersByTime(1000);
    await t.mutation(internal.bridge.drain, {});
    const since = Date.now();
    vi.advanceTimersByTime(1000);
    await t.run(async (ctx) => {
      for (let index = 0; index < 5; index++) await ctx.scheduler.runAfter(60_000, sweep, {});
    });
    await t.mutation(internal.bridge.freeze, {});

    // The first page reaches back far enough.
    const recent = await t.action(internal.bridge.scanJobs, { cursor: null, since });
    expect(recent).toMatchObject({ isDone: true, seen: 200, held: 0 });
    expect(await t.action(internal.bridge.scanJobs, { cursor: null })).toMatchObject({
      isDone: true,
      seen: 255,
      held: 0,
    });
    const kept = await t.action(internal.bridge.scanJobs, { cursor: null, hold: true });
    expect(kept).toMatchObject({ isDone: true, held: 255 });
    const after = await t.action(internal.bridge.scanJobs, { cursor: null, hold: true });
    expect(after).toMatchObject({ jobs: [], held: 0 });
    const rows = await t.run(async (ctx) => await ctx.db.query("bridgeHeldJobs").collect());
    expect(new Set(rows.map((row) => row.jobId)).size).toBe(255);
  });

  it("makes a scheduled action wait while jobs are paused, and keeps it", async () => {
    vi.useFakeTimers();
    const { t, channelId, alice } = await workspace();
    await t.mutation(internal.bridge.drain, {});
    await t.mutation(internal.bridge.pauseJobs, {});
    const messageId = await alice.mutation(api.messages.send, { channelId, body: "accepted" });
    const deliveries = async () =>
      (await pendingJobs(t)).filter((job) => job.name.endsWith("dispatchForMessage"));
    const [before] = await deliveries();

    vi.advanceTimersByTime(1);
    await t.finishInProgressScheduledFunctions();
    const [waiting, ...others] = await deliveries();
    expect(others).toEqual([]);
    expect(waiting?.id).not.toBe(before?.id);
    expect(waiting?.state).toBe("pending");
    expect(waiting?.scheduledTime).toBeGreaterThan(Date.now());

    await t.mutation(internal.bridge.freeze, {});
    if (waiting === undefined) throw new Error("missing job");
    await t.mutation(internal.bridge.holdJobs, { ids: [waiting.id] });
    expect(await pendingJobs(t)).toEqual([]);
    await t.mutation(internal.bridge.unfreeze, {});
    const [restored] = await deliveries();
    if (restored === undefined) throw new Error("missing job");
    const row = await t.run(
      async (ctx) => await ctx.db.system.get("_scheduled_functions", restored.id),
    );
    expect(row?.args[0]).toEqual({ messageId });
  });

  it("gives a refused mutation its effect back on rollback", async () => {
    vi.useFakeTimers();
    const { t, channelId } = await workspace();
    const typing = async () => await t.run(async (ctx) => await ctx.db.query("typing").take(10));
    await t.run(async (ctx) => {
      await ctx.db.insert("typing", { channelId, userId: "alice", expiresAt: Date.now() - 1 });
      await ctx.scheduler.runAfter(0, internal.typing.purgeExpired, {});
    });
    // The job is due, but the freeze comes first.
    await freeze(t);
    vi.advanceTimersByTime(1);
    await t.finishInProgressScheduledFunctions();
    expect(await typing()).toHaveLength(1);
    const [refused] = await pendingJobs(t);
    expect(refused?.state).toBe("failed");
    if (refused === undefined) throw new Error("missing job");

    expect(await t.mutation(internal.bridge.holdJobs, { ids: [refused.id] })).toEqual({ held: 1 });
    expect(await t.mutation(internal.bridge.holdJobs, { ids: [refused.id] })).toEqual({ held: 0 });
    expect(await pendingJobs(t)).toEqual([]);
    await t.mutation(internal.bridge.unfreeze, {});
    vi.advanceTimersByTime(1);
    await t.finishInProgressScheduledFunctions();
    expect(await typing()).toEqual([]);
  });

  it("reopens writes after a rollback", async () => {
    const { t, channelId, alice } = await workspace();
    await freeze(t);
    await t.mutation(internal.bridge.unfreeze, {});
    await alice.mutation(api.messages.send, { channelId, body: "open again" });
  });
});

describe("readiness", () => {
  it("reports each unfinished backfill and finishes them", async () => {
    vi.useFakeTimers();
    const { t } = await workspace();
    await storeBlob(t, 1);
    const before = await t.query(internal.bridge.readiness, {});
    expect(before.backfills).toMatchObject({
      memberRoles: false,
      attachmentScopes: false,
      memberCount: false,
      instanceCounters: false,
      setupMigrations: false,
      encryptionKey: false,
      ownerIds: true,
    });
    await t.mutation(internal.maintenance.backfillMemberRoles, {});
    await t.mutation(internal.maintenance.backfillAttachmentScopes, {});
    await t.mutation(internal.maintenance.backfillMemberCount, {});
    await t.mutation(internal.maintenance.backfillInstanceCounters, {});
    await t.mutation(internal.setupState.restrictKanbanEditing, {});
    await t.mutation(internal.setupState.grantScheduledCallsView, {});
    await t.action(internal.encryptionKeys.ensureRegistered, {});
    await t.finishAllScheduledFunctions(() => vi.runAllTimers());
    const after = await t.query(internal.bridge.readiness, {});
    expect(Object.values(after.backfills).every(Boolean)).toBe(true);
    expect(after.tables).toContain("messages");
    expect(JSON.stringify(after)).not.toContain(KEY);
  });

  it("runs a whole backfill at once, beside the cron, and counts each row once", async () => {
    const { t, channelId } = await workspace();
    const messages = 1300;
    await t.run(async (ctx) => {
      for (let index = 0; index < messages; index++) {
        await ctx.db.insert("messages", {
          channelId,
          authorId: "alice",
          ciphertext: "legacy",
          attachmentIds: [],
          mentionUserIds: [],
        });
      }
    });
    const key = "attachmentScopes" as const;
    const before = await t.query(internal.bridge.backfillPlace, { key });
    expect(before).toMatchObject({ done: false, processed: 0, next: before.first });
    // The cron has begun.
    await t.mutation(internal.maintenance.backfillAttachmentScopes, {});
    const begun = await t.query(internal.bridge.backfillPlace, { key });
    expect(begun).toMatchObject({ done: false, processed: 500, first: before.first });
    expect(begun.next).toBeTypeOf("number");

    const [driven] = await Promise.all([
      t.action(internal.bridge.driveBackfill, { key }),
      t.mutation(internal.maintenance.backfillAttachmentScopes, {}),
    ]);
    const finished = { done: true, processed: messages, first: null, next: null, last: null };
    expect(driven).toEqual(finished);
    expect(await t.query(internal.bridge.backfillPlace, { key })).toEqual(finished);
    const { backfills, migrations } = await t.query(internal.bridge.readiness, {});
    expect(backfills.attachmentScopes).toBe(true);
    expect(migrations.progress).toEqual([{ key, processed: messages, skippedReferences: 0 }]);
  });
});

describe("guarded builders", () => {
  it("are used by every module that writes", () => {
    const root = fileURLToPath(new URL("../convex", import.meta.url));
    const unguarded = readdirSync(root, { recursive: true, encoding: "utf8" })
      .filter((file) => file.endsWith(".ts") && !file.startsWith("_generated"))
      .filter((file) =>
        [
          ...readFileSync(join(root, file), "utf8").matchAll(
            /import \{([^}]*)\} from "[^"]*_generated\/server"/g,
          ),
        ].some((match) =>
          /\b(?:mutation|internalMutation|action|internalAction|httpAction)\b/.test(match[1] ?? ""),
        ),
      )
      .map((file) => file.replaceAll("\\", "/"));
    expect(unguarded.sort()).toEqual(["bridge.ts", "lib/functions.ts"]);
  });
});
