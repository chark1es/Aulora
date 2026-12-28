import { ConvexError, v } from "convex/values";
import { internal } from "./_generated/api";
import { writeAudit } from "./lib/audit";
import { backupHistory, backupProblem } from "./lib/backupHistory";
import {
  expireOldRequests,
  noteRunner,
  openRequest,
  REQUEST_MAX_AGE_MS,
  RUNNER_SILENT_MS,
  runnerState,
  settleRequest,
  takeRequest,
  waitingRequest,
} from "./lib/backupRequests";
import { verifySetupToken } from "./lib/crypto";
import { readFreezePhase } from "./lib/freeze";
import { internalMutation, mutation, query } from "./lib/functions";
import { loadInstanceSettings, requireInstanceAdmin } from "./lib/instance";

/**
 * Backup bookkeeping. Convex cannot run `convex export` or `pg_dump` itself, so
 * the nightly cron and the manual control only record the *intent*; the outside
 * backup runner (`infra/docker/backup`) performs the export and upload and
 * reports the result back through `record`. Rows hold no key material or data.
 *
 * The runner keeps its own nightly schedule. With `poll` it asks for manual
 * requests and whether nightly backups are on; see `lib/backupRequests.ts`.
 */

const NIGHTLY_SCHEDULE = "0 3 * * *";

/** Recent backup runs, newest first, for the instance admin panel. */
export const list = query({
  args: {},
  handler: async (ctx) => {
    await requireInstanceAdmin(ctx);
    const rows = await backupHistory(ctx).take(50);
    return rows.map((row) => ({
      id: row._id,
      trigger: row.trigger,
      status: row.status,
      startedAt: row.startedAt,
      finishedAt: row.finishedAt ?? null,
      sizeBytes: row.sizeBytes ?? null,
      location: row.location ?? null,
      message: row.message ?? null,
    }));
  },
});

/** Backup policy plus whether a runner is configured. */
export const status = query({
  args: {},
  handler: async (ctx) => {
    await requireInstanceAdmin(ctx);
    const settings = await loadInstanceSettings(ctx);
    const lastRun = await backupHistory(ctx).first();
    const runnerConfigured =
      process.env.BACKUP_TOKEN !== undefined && process.env.BACKUP_TOKEN.trim().length > 0;
    return {
      enabled: settings.backupsEnabled,
      runnerConfigured,
      schedule: NIGHTLY_SCHEDULE,
      lastRun,
      problem: await backupProblem(ctx, settings, runnerConfigured),
      runner: await runnerState(ctx),
      request: await openRequest(ctx),
      frozen: (await readFreezePhase(ctx)) === "frozen",
    };
  },
});

/**
 * Asks the runner for a backup. A request that is already waiting or running is
 * returned instead of adding a second one. Refused when no runner would take it.
 */
export const request = mutation({
  args: {},
  handler: async (ctx) => {
    const { userId } = await requireInstanceAdmin(ctx);
    const startedAt = Date.now();
    const { seenAt } = await runnerState(ctx);
    if (seenAt === null) {
      throw new ConvexError(
        "No backup runner takes requests here. Start it, or update it together with the server.",
      );
    }
    if (seenAt < startedAt - RUNNER_SILENT_MS) {
      throw new ConvexError(
        "The backup runner has stopped reporting. On the server, check: docker compose logs backup",
      );
    }
    const open = await openRequest(ctx);
    if (open !== null && open.startedAt >= startedAt - REQUEST_MAX_AGE_MS) {
      return open._id;
    }
    const id = await ctx.db.insert("backups", {
      trigger: "manual",
      status: "requested",
      startedAt,
    });
    await writeAudit(ctx, {
      actorId: userId,
      action: "instance.backup.request",
      targetId: id,
    });
    await ctx.scheduler.runAfter(RUNNER_SILENT_MS, internal.backups.settle, { id });
    return id;
  },
});

/** Ends a request whose runner disappeared. Repeats only while one is open. */
export const settle = internalMutation({
  args: { id: v.id("backups") },
  handler: async (ctx, { id }) => {
    if (await settleRequest(ctx, id)) {
      await ctx.scheduler.runAfter(RUNNER_SILENT_MS, internal.backups.settle, { id });
    }
    return null;
  },
});

function assertRunner(token: string): void {
  if (!verifySetupToken(token, process.env.BACKUP_TOKEN)) {
    throw new Error("Invalid backup token");
  }
}

/**
 * What the runner asks twice a minute, and before each nightly backup. It reads
 * at most three documents and no clock, so Convex answers from its cache until a
 * request, the freeze or the instance settings change.
 */
export const poll = query({
  args: { token: v.string() },
  handler: async (ctx, { token }) => {
    assertRunner(token);
    const nightly = (await loadInstanceSettings(ctx)).backupsEnabled;
    if ((await readFreezePhase(ctx)) === "frozen") {
      return { frozen: true, requested: false, nightly };
    }
    return { frozen: false, requested: (await waitingRequest(ctx)) !== null, nightly };
  },
});

/** The runner is alive and works on `running`, or on no request. */
export const checkIn = mutation({
  args: {
    token: v.string(),
    running: v.union(v.id("backups"), v.null()),
    /** It just left out a nightly backup because they are turned off. */
    skipped: v.optional(v.boolean()),
  },
  handler: async (ctx, { token, running, skipped }) => {
    assertRunner(token);
    await noteRunner(ctx, running, skipped);
    return null;
  },
});

/** Gives the waiting request to the runner, which must then `record` its result. */
export const claim = mutation({
  args: { token: v.string() },
  handler: async (ctx, { token }) => {
    assertRunner(token);
    await noteRunner(ctx, null);
    return await takeRequest(ctx);
  },
});

function clamp(value: string | undefined, max: number): string | undefined {
  if (value === undefined) {
    return undefined;
  }
  const trimmed = value.trim();
  return trimmed.length === 0 ? undefined : trimmed.slice(0, max);
}

/**
 * Records the outcome reported by the backup runner. Gated by the one-time
 * `BACKUP_TOKEN` deployment secret with a constant-time comparison, so the
 * runner needs no user session.
 */
export const record = mutation({
  args: {
    token: v.string(),
    status: v.union(v.literal("running"), v.literal("succeeded"), v.literal("failed")),
    startedAt: v.number(),
    finishedAt: v.optional(v.number()),
    sizeBytes: v.optional(v.number()),
    location: v.optional(v.string()),
    message: v.optional(v.string()),
    trigger: v.optional(v.union(v.literal("cron"), v.literal("manual"))),
    /** The claimed request this result answers. Older runners never send it. */
    requestId: v.optional(v.id("backups")),
  },
  handler: async (ctx, args) => {
    assertRunner(args.token);
    const sizeBytes =
      args.sizeBytes !== undefined && Number.isFinite(args.sizeBytes) && args.sizeBytes >= 0
        ? Math.floor(args.sizeBytes)
        : undefined;
    const location = clamp(args.location, 300);
    const message = clamp(args.message, 500);
    const result = {
      status: args.status,
      startedAt: args.startedAt,
      ...(args.finishedAt !== undefined ? { finishedAt: args.finishedAt } : {}),
      ...(sizeBytes !== undefined ? { sizeBytes } : {}),
      ...(location !== undefined ? { location } : {}),
      ...(message !== undefined ? { message } : {}),
    };
    const request = args.requestId === undefined ? null : await ctx.db.get(args.requestId);
    if (request?.trigger === "manual") {
      // Also after `settle` gave up on it: the runner knows how it really ended.
      await ctx.db.patch(request._id, { message: undefined, ...result });
      return { ok: true as const, id: request._id };
    }
    const id = await ctx.db.insert("backups", { trigger: args.trigger ?? "cron", ...result });
    return { ok: true as const, id };
  },
});

/**
 * Cron entry point: records the nightly intent when backups and reporting are configured.
 * The actual export + dump + upload is the backup runner's job.
 */
export const nightly = internalMutation({
  args: {},
  handler: async (ctx) => {
    await expireOldRequests(ctx);
    const settings = await loadInstanceSettings(ctx);
    if (!settings.backupsEnabled || !process.env.BACKUP_TOKEN?.trim()) {
      return null;
    }
    const id = await ctx.db.insert("backups", {
      trigger: "cron",
      status: "requested",
      startedAt: Date.now(),
    });
    return id;
  },
});
