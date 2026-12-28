import type { QueryCtx } from "../_generated/server";

/** Cron intents do not represent runner activity; retain manual requests. */
export function backupHistory(ctx: QueryCtx) {
  return ctx.db
    .query("backups")
    .withIndex("by_started")
    .order("desc")
    .filter((q) => q.or(q.neq(q.field("trigger"), "cron"), q.neq(q.field("status"), "requested")));
}

/** What an owner has to look into; `null` when the runner reports as expected. */
export type BackupProblem =
  | { readonly kind: "failed"; readonly since: number; readonly message: string | null }
  | { readonly kind: "missed"; readonly since: number }
  | null;

/**
 * The cron writes its intent at 03:00 UTC, but the operator chooses the runner's
 * hour. A run may start this long before the intent of the same night.
 */
const EARLY_RUN_MS = 4 * 60 * 60 * 1000;

/**
 * A runner that crashes, or never starts, cannot report that itself. The cron
 * still records an intent every night, so two intents after the last report
 * mean that a whole night passed without a backup. One intent is normal: its
 * run may be later that day. Comparing rows instead of the clock keeps the
 * query cached, and the next intent refreshes it.
 */
export async function backupProblem(ctx: QueryCtx, expected: boolean): Promise<BackupProblem> {
  const report = await ctx.db
    .query("backups")
    .withIndex("by_started")
    .order("desc")
    .filter((q) => q.neq(q.field("status"), "requested"))
    .first();
  if (expected) {
    const unanswered = await ctx.db
      .query("backups")
      .withIndex("by_started", (q) => q.gt("startedAt", (report?.startedAt ?? 0) + EARLY_RUN_MS))
      .filter((q) => q.and(q.eq(q.field("trigger"), "cron"), q.eq(q.field("status"), "requested")))
      .take(2);
    const [first, second] = unanswered;
    if (first !== undefined && second !== undefined) {
      return { kind: "missed", since: first.startedAt };
    }
  }
  if (report?.status === "failed") {
    return { kind: "failed", since: report.startedAt, message: report.message ?? null };
  }
  return null;
}
