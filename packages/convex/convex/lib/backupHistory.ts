import type { QueryCtx } from "../_generated/server";
import type { InstanceSettingsValues } from "./instance";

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
 * query cached, and the next intent refreshes it. Intents from before the owner
 * last changed the setting don't count: the runner may have been told to skip.
 */
export async function backupProblem(
  ctx: QueryCtx,
  settings: InstanceSettingsValues,
  runnerConfigured: boolean,
): Promise<BackupProblem> {
  const report = await ctx.db
    .query("backups")
    .withIndex("by_started")
    .order("desc")
    .filter((q) => q.neq(q.field("status"), "requested"))
    .first();
  if (settings.backupsEnabled && runnerConfigured) {
    const from = Math.max((report?.startedAt ?? 0) + EARLY_RUN_MS, settings.backupsChangedAt ?? 0);
    const unanswered = await ctx.db
      .query("backups")
      .withIndex("by_started", (q) => q.gt("startedAt", from))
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

/** The newest row of one kind; its rows are few, and the index reads only one. */
async function newest(
  ctx: QueryCtx,
  trigger: "cron" | "manual",
  status: "requested" | "succeeded",
): Promise<number | null> {
  const row = await ctx.db
    .query("backups")
    .withIndex("by_trigger_status", (q) => q.eq("trigger", trigger).eq("status", status))
    .order("desc")
    .first();
  return row?.startedAt ?? null;
}

/** The last night on which nightly backups were on. */
export async function lastNightOn(ctx: QueryCtx): Promise<number | null> {
  return await newest(ctx, "cron", "requested");
}

export interface NightlyOff {
  /** Exact if `confirmed`, else the last night the server expected a backup. */
  readonly since: number | null;
  /**
   * False when they were turned off before the runner followed the setting. It
   * went on making backups then, so the owner may rely on them.
   */
  readonly confirmed: boolean;
  readonly lastSuccessAt: number | null;
}

/** What the owner should know while nightly backups are off; `null` while on. */
export async function nightlyOff(
  ctx: QueryCtx,
  settings: InstanceSettingsValues,
): Promise<NightlyOff | null> {
  if (settings.backupsEnabled) return null;
  const successes = [
    (await newest(ctx, "cron", "succeeded")) ?? 0,
    (await newest(ctx, "manual", "succeeded")) ?? 0,
  ];
  return {
    since: settings.backupsChangedAt ?? (await lastNightOn(ctx)),
    confirmed: settings.backupsChangedAt !== null,
    lastSuccessAt: Math.max(...successes) || null,
  };
}
