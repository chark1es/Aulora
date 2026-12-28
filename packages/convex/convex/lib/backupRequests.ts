import type { Doc, Id } from "../_generated/dataModel";
import type { MutationCtx, QueryCtx } from "../_generated/server";

/**
 * "Request backup now". The panel stores a request as a manual `backups` row.
 * The runner finds it (`backups.poll`), takes it (`backups.claim`) and reports
 * on the same row (`backups.record`): requested, running, succeeded or failed.
 *
 * An expired request is a failed one with the reason, not a status of its own.
 * Clients and servers from before this feature would not know a new value.
 */

const MINUTE = 60_000;

/** The runner checks in every 5 minutes, also during a backup. */
export const RUNNER_SILENT_MS = 15 * MINUTE;

/** Older requests are never run. It also covers rows from before runners took any. */
export const REQUEST_MAX_AGE_MS = 24 * 60 * MINUTE;

const BATCH = 20;

const EXPIRED =
  "Expired: no backup runner picked this request up. Check: docker compose logs backup";
const STOPPED =
  "The backup runner stopped before this backup finished. Check: docker compose logs backup";

interface RunnerState {
  readonly seenAt: number | null;
  readonly skippedAt: number | null;
}

export async function runnerState(ctx: QueryCtx): Promise<RunnerState> {
  const row = await ctx.db.query("backupRunner").first();
  return { seenAt: row?.seenAt ?? null, skippedAt: row?.skippedAt ?? null };
}

function manual(ctx: QueryCtx, status: "requested" | "running") {
  return ctx.db
    .query("backups")
    .withIndex("by_trigger_status", (q) => q.eq("trigger", "manual").eq("status", status));
}

/** The newest request that is waiting or running, whatever its age. */
export async function openRequest(ctx: QueryCtx): Promise<Doc<"backups"> | null> {
  return (await manual(ctx, "running").order("desc").first()) ?? (await waitingRequest(ctx));
}

export async function waitingRequest(ctx: QueryCtx): Promise<Doc<"backups"> | null> {
  return await manual(ctx, "requested").order("desc").first();
}

async function fail(ctx: MutationCtx, id: Id<"backups">, message: string): Promise<void> {
  await ctx.db.patch(id, { status: "failed", finishedAt: Date.now(), message });
}

/** Closes requests nobody took in time. */
export async function expireOldRequests(ctx: MutationCtx): Promise<void> {
  const oldest = await manual(ctx, "requested").order("asc").take(BATCH);
  for (const row of oldest) {
    if (row.startedAt < Date.now() - REQUEST_MAX_AGE_MS) await fail(ctx, row._id, EXPIRED);
  }
}

/**
 * Notes that the runner is alive and which request it is working on. Any other
 * running one belongs to a runner that was restarted, or ended without a report.
 */
export async function noteRunner(
  ctx: MutationCtx,
  running: Id<"backups"> | null,
  skipped = false,
): Promise<void> {
  const row = await ctx.db.query("backupRunner").first();
  const seenAt = Date.now();
  const state = { seenAt, ...(skipped ? { skippedAt: seenAt } : {}) };
  if (row === null) await ctx.db.insert("backupRunner", state);
  else await ctx.db.patch(row._id, state);
  for (const left of await manual(ctx, "running").take(BATCH)) {
    if (left._id !== running) await fail(ctx, left._id, STOPPED);
  }
}

/** Hands the newest request to the runner. One backup answers all that wait. */
export async function takeRequest(ctx: MutationCtx): Promise<Id<"backups"> | null> {
  await expireOldRequests(ctx);
  const [newest, ...others] = await manual(ctx, "requested").order("desc").take(BATCH);
  if (newest === undefined || newest.startedAt < Date.now() - REQUEST_MAX_AGE_MS) return null;
  for (const row of others) await fail(ctx, row._id, "Not run: a newer request replaced this one.");
  await ctx.db.patch(newest._id, { status: "running" });
  return newest._id;
}

/**
 * Looks after one request when nothing else would, because the runner is gone.
 * Returns true while the request is still open and needs another look.
 */
export async function settleRequest(ctx: MutationCtx, id: Id<"backups">): Promise<boolean> {
  const row = await ctx.db.get(id);
  if (row === null || (row.status !== "requested" && row.status !== "running")) return false;
  const now = Date.now();
  const alive = ((await runnerState(ctx)).seenAt ?? 0) > now - RUNNER_SILENT_MS;
  const waitedTooLong = row.status === "requested" && row.startedAt < now - REQUEST_MAX_AGE_MS;
  if (alive && !waitedTooLong) return true;
  await fail(ctx, id, row.status === "running" ? STOPPED : EXPIRED);
  return false;
}
