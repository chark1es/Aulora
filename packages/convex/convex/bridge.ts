import { makeFunctionReference } from "convex/server";
import { ConvexError, convexToJson, jsonToConvex, type Value, v } from "convex/values";
import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
// The freeze controls must work while everything else is refused, so this is the
// one module that uses the unguarded builders. Whatever stores something else takes
// the guarded one.
import {
  internalAction,
  internalMutation,
  internalQuery,
  type QueryCtx,
} from "./_generated/server";
import { endCall } from "./lib/calls";
import { getEkmSettings } from "./lib/ekm";
import { API_VERSION, AULORA_VERSION } from "./lib/env";
import { type ActionPhase, readFreezePhase } from "./lib/freeze";
import { internalAction as guardedInternalAction } from "./lib/functions";
import { ownerIdsOf } from "./lib/owners";
import { openString, sealString } from "./lib/sse";
import schema from "./schema";

/**
 * Operator controls for the final 1.x export. Every function is internal, so
 * only the deployment's admin key can run it. `infra/docker/backup/bridge.mjs`
 * drives them in order; `docs/rust-redesign/bridge-export.md` is the contract.
 */

const CALLS_PER_RUN = 10;
const JOBS_PER_PAGE = 200;
/** One run of `scanJobs` ends after so many pages, or soon after so many jobs. */
const PAGES_PER_SCAN = 200;
const JOBS_PER_SCAN = 1000;
const HELD_JOBS_PER_RUN = 100;
/** One run of `driveBackfill` ends after so many pages, so that the operator hears of it. */
const PAGES_PER_DRIVE = 20;
/** One-time upgrades `setup` records in `server.appliedMigrations`. */
const REQUIRED_MIGRATIONS = ["restrict-kanban-editing", "grant-scheduled-calls-view"] as const;

const phaseValidator = v.union(
  v.literal("open"),
  v.literal("draining"),
  v.literal("pausing"),
  v.literal("frozen"),
);

/** The current phase, for actions and HTTP routes. */
export const phase = internalQuery({
  args: {},
  returns: phaseValidator,
  handler: async (ctx): Promise<ActionPhase> => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row === null) return "open";
    return row.phase === "draining" && row.jobsPausedAt !== undefined ? "pausing" : row.phase;
  },
});

/** Announces the move and stops new calls. Messages are still accepted. */
export const drain = internalMutation({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row === null) {
      await ctx.db.insert("bridgeFreeze", { phase: "draining", drainingAt: Date.now() });
      return { phase: "draining" as const };
    }
    return { phase: row.phase };
  },
});

/** Ends live calls a few at a time. Run until `remaining` is false. */
export const endCalls = internalMutation({
  args: {},
  handler: async (ctx) => {
    if ((await readFreezePhase(ctx)) !== "draining") {
      throw new ConvexError("Start the drain before ending calls");
    }
    let ended = 0;
    for (const status of ["ringing", "active"] as const) {
      const calls = await ctx.db
        .query("calls")
        .withIndex("by_status", (q) => q.eq("status", status))
        .take(CALLS_PER_RUN - ended);
      for (const call of calls) {
        await endCall(ctx, call);
        ended++;
      }
      if (ended === CALLS_PER_RUN) break;
    }
    return { ended, remaining: ended === CALLS_PER_RUN };
  },
});

/**
 * Keeps scheduled actions from starting, while everything else goes on. Once the
 * running ones have finished, the freeze can't cut an action short: it can only
 * refuse mutations, and those leave nothing behind.
 */
export const pauseJobs = internalMutation({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row === null) {
      throw new ConvexError("Drain the server before pausing its jobs");
    }
    if (row.phase === "draining" && row.jobsPausedAt === undefined) {
      await ctx.db.patch(row._id, { jobsPausedAt: Date.now() });
    }
    return null;
  },
});

/** Refuses every later write in the same transaction order as the write itself. */
export const freeze = internalMutation({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row === null) {
      throw new ConvexError("Drain the server before freezing it");
    }
    if (row.phase === "frozen") {
      return { phase: "frozen" as const, frozenAt: row.frozenAt ?? 0 };
    }
    for (const status of ["ringing", "active"] as const) {
      const live = await ctx.db
        .query("calls")
        .withIndex("by_status", (q) => q.eq("status", status))
        .first();
      if (live !== null) {
        throw new ConvexError("End every call before freezing the server");
      }
    }
    const frozenAt = Date.now();
    await ctx.db.patch(row._id, { phase: "frozen", frozenAt });
    return { phase: "frozen" as const, frozenAt };
  },
});

type JobId = Id<"_scheduled_functions">;

interface EndedJob {
  readonly _id: JobId;
  readonly state: { readonly kind: string };
  readonly completedTime?: number | undefined;
}

/**
 * True for a job the freeze refused and nobody has held yet. Scheduled actions
 * have finished or wait when the freeze begins (`jobAction`), so a job that
 * fails afterwards is a mutation. Its transaction left nothing behind and it can
 * safely run again.
 */
async function isRefused(
  ctx: QueryCtx,
  job: EndedJob,
  frozenAt: number | undefined,
): Promise<boolean> {
  if (job.state.kind !== "failed" || frozenAt === undefined) return false;
  if ((job.completedTime ?? 0) < frozenAt) return false;
  const held = await ctx.db
    .query("bridgeHeldJobs")
    .withIndex("by_job", (q) => q.eq("jobId", job._id))
    .first();
  return held === null;
}

interface FoundJob {
  readonly id: JobId;
  readonly name: string;
  readonly scheduledTime: number;
  readonly state: string;
}

interface JobsPage {
  readonly jobs: FoundJob[];
  readonly cursor: string;
  readonly isDone: boolean;
}

/**
 * One page of unfinished or, once frozen, refused jobs. Convex keeps finished
 * jobs for a week without an index on their state, so the caller pages through.
 */
export const jobs = internalQuery({
  args: { cursor: v.union(v.string(), v.null()) },
  handler: async (ctx, args): Promise<JobsPage> => {
    const frozenAt = (await ctx.db.query("bridgeFreeze").first())?.frozenAt;
    const page = await ctx.db.system
      .query("_scheduled_functions")
      .order("desc")
      .paginate({ numItems: JOBS_PER_PAGE, cursor: args.cursor });
    const found: FoundJob[] = [];
    for (const job of page.page) {
      const { kind } = job.state;
      if (kind === "pending" || kind === "inProgress" || (await isRefused(ctx, job, frozenAt))) {
        found.push({ id: job._id, name: job.name, scheduledTime: job.scheduledTime, state: kind });
      }
    }
    return {
      jobs: found,
      cursor: page.continueCursor,
      isDone: page.isDone,
    };
  },
});

/**
 * Many pages of `jobs` in one run. Every message leaves a finished job for a week,
 * and starting the operator's tool anew for each page takes about half a second.
 */
export const scanJobs = internalAction({
  args: { cursor: v.union(v.string(), v.null()) },
  handler: async (ctx, args): Promise<JobsPage> => {
    const found: FoundJob[] = [];
    let cursor = args.cursor;
    for (let pages = 1; ; pages++) {
      const page: JobsPage = await ctx.runQuery(internal.bridge.jobs, { cursor });
      found.push(...page.jobs);
      cursor = page.cursor;
      if (page.isDone || pages >= PAGES_PER_SCAN || found.length >= JOBS_PER_SCAN) {
        return { jobs: found, cursor, isDone: page.isDone };
      }
    }
  },
});

function heldJobContext(recordId: string) {
  return { scope: "bridge.heldJob", recordId } as const;
}

/**
 * Keeps jobs for a rollback: pending ones, which leave the scheduler before they
 * run and are refused, and those already refused. Arguments can carry an invite
 * code, so they are sealed.
 */
export const holdJobs = internalMutation({
  args: { ids: v.array(v.id("_scheduled_functions")) },
  handler: async (ctx, args) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row?.phase !== "frozen") {
      throw new ConvexError("Jobs are only held while the server is frozen");
    }
    if (args.ids.length > HELD_JOBS_PER_RUN) {
      throw new ConvexError(`Hold at most ${HELD_JOBS_PER_RUN} jobs at a time`);
    }
    let held = 0;
    for (const id of args.ids) {
      const job = await ctx.db.system.get("_scheduled_functions", id);
      if (job === null) continue;
      const pending = job.state.kind === "pending";
      if (!pending && !(await isRefused(ctx, job, row.frozenAt))) continue;
      await ctx.db.insert("bridgeHeldJobs", {
        jobId: id,
        name: job.name,
        scheduledTime: job.scheduledTime,
        argsCiphertext: await sealString(
          heldJobContext(id),
          JSON.stringify(convexToJson((job.args[0] ?? {}) as Value)),
        ),
      });
      if (pending) await ctx.scheduler.cancel(id);
      held++;
    }
    return { held };
  },
});

/**
 * Rolls the freeze back: writes reopen, then held jobs return to the scheduler
 * with their original time. Run until `remaining` is false.
 */
export const unfreeze = internalMutation({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    if (row !== null) {
      await ctx.db.delete(row._id);
    }
    const held = await ctx.db.query("bridgeHeldJobs").take(HELD_JOBS_PER_RUN);
    for (const job of held) {
      const args = jsonToConvex(
        JSON.parse(await openString(heldJobContext(job.jobId), job.argsCiphertext)),
      ) as Record<string, Value>;
      await ctx.scheduler.runAt(
        Math.max(Date.now(), job.scheduledTime),
        // The scheduler reports `file.js:name`; a reference omits the extension.
        makeFunctionReference<"mutation">(job.name.replace(/\.js(?=:|$)/, "")),
        args,
      );
      await ctx.db.delete(job._id);
    }
    return { phase: "open" as const, restored: held.length, remaining: held.length > 0 };
  },
});

/** The backfills that go page by page and keep their place. */
const pagedBackfill = v.union(v.literal("memberRoles"), v.literal("attachmentScopes"));

interface BackfillPlace {
  readonly done: boolean;
  readonly processed: number;
  /** When the first, the next and the last row were made that it reads in this order. */
  readonly first: number | null;
  readonly next: number | null;
  readonly last: number | null;
}

/** How far one of them is. Counting what is left would read as much as the backfill does. */
export const backfillPlace = internalQuery({
  args: { key: pagedBackfill },
  handler: async (ctx, args): Promise<BackfillPlace> => {
    const roles = args.key === "memberRoles";
    const server = await ctx.db.query("server").first();
    const progress = await ctx.db
      .query("migrationProgress")
      .withIndex("by_key", (q) => q.eq("key", args.key))
      .unique();
    const processed = progress?.processed ?? 0;
    const flag = roles ? server?.memberRolesBackfilled : server?.attachmentScopesBackfilled;
    if (flag === true) return { done: true, processed, first: null, next: null, last: null };
    const older = roles
      ? server?.memberRolesBackfillCursor
      : server?.attachmentScopesBackfillCursor;
    const cursor = progress?.cursor ?? older ?? null;
    const rows = () => (roles ? ctx.db.query("members") : ctx.db.query("messages"));
    const next = await rows().paginate({ numItems: 1, cursor });
    return {
      done: false,
      processed,
      first: (await rows().first())?._creationTime ?? null,
      next: next.page[0]?._creationTime ?? null,
      last: (await rows().order("desc").first())?._creationTime ?? null,
    };
  },
});

/**
 * Runs the next pages of a backfill, which otherwise does one a minute so that
 * nobody notices it. The cron may go on beside it: every page reads and moves the
 * same progress row, so of two at once one starts again behind the other.
 */
export const driveBackfill = guardedInternalAction({
  args: { key: pagedBackfill },
  handler: async (ctx, args): Promise<BackfillPlace> => {
    const page =
      args.key === "memberRoles"
        ? internal.maintenance.backfillMemberRoles
        : internal.maintenance.backfillAttachmentScopes;
    for (let pages = 0; pages < PAGES_PER_DRIVE; pages++) await ctx.runMutation(page, {});
    return await ctx.runQuery(internal.bridge.backfillPlace, { key: args.key });
  },
});

/**
 * Everything the export must know that is not in the snapshot itself, plus each
 * backfill with whether it finished. Holds no secret.
 */
export const readiness = internalQuery({
  args: {},
  handler: async (ctx) => {
    const row = await ctx.db.query("bridgeFreeze").first();
    const server = await ctx.db.query("server").first();
    const settings = await ctx.db.query("instanceSettings").first();
    const ekm = getEkmSettings(process.env);
    const keys = await ctx.db.query("encryptionKeys").withIndex("by_key_version").take(1000);
    const applied = server?.appliedMigrations ?? [];
    const progress = await ctx.db.query("migrationProgress").withIndex("by_key").take(100);
    const backfills = {
      memberRoles: server?.memberRolesBackfilled === true,
      attachmentScopes: server?.attachmentScopesBackfilled === true,
      memberCount: server?.memberCount !== undefined,
      instanceCounters:
        settings?.fileCount !== undefined &&
        settings.fileBytes !== undefined &&
        settings.channelCount !== undefined &&
        settings.deviceCount !== undefined,
      ownerIds: server?.ownerIds?.includes(server.ownerId) === true,
      ownerDeletions: (server?.ownerDeletionReservations ?? []).length === 0,
      setupMigrations: REQUIRED_MIGRATIONS.every((key) => applied.includes(key)),
      encryptionKey: keys.some(
        (key) => key.status === "active" && key.keyVersion === ekm.keyVersion,
      ),
    };
    return {
      version: AULORA_VERSION,
      apiVersion: API_VERSION,
      initialized: server !== null,
      ownerIds: ownerIdsOf(server),
      freeze: {
        id: row?._id ?? null,
        phase: row?.phase ?? ("open" as const),
        drainingAt: row?.drainingAt ?? null,
        jobsPausedAt: row?.jobsPausedAt ?? null,
        frozenAt: row?.frozenAt ?? null,
      },
      backfills,
      migrations: {
        applied: [...applied],
        progress: progress.map((entry) => ({
          key: entry.key,
          processed: entry.processed,
          skippedReferences: entry.skippedReferences,
        })),
      },
      encryption: {
        provider: ekm.provider,
        kekId: ekm.kekId,
        activeKeyVersion: ekm.keyVersion,
        registered: keys.map((key) => ({
          keyVersion: key.keyVersion,
          provider: key.provider,
          kekId: key.kekId,
          status: key.status,
        })),
      },
      tables: Object.keys(schema.tables).sort(),
    };
  },
});
