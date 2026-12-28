import { ConvexError } from "convex/values";
import type { QueryCtx } from "../_generated/server";

/**
 * The 2.0 cutover freeze (see `docs/rust-redesign/bridge-export.md`).
 *
 * `open` is normal operation and has no row. `draining` still accepts writes so
 * queued sends can land, but no call may start. `frozen` refuses every write,
 * job and external delivery; reads, session checks and downloads continue.
 */
export type FreezePhase = "open" | "draining" | "frozen";

/**
 * What actions see. `pausing` is the end of `draining`: writes still work, but
 * a scheduled action waits, so none is halfway when the freeze begins.
 */
export type ActionPhase = FreezePhase | "pausing";

/**
 * Released clients queue a send locally when an error reads as an outage (see
 * `isConnectivityError` in `@aulora/core`). "temporarily unavailable" keeps the
 * text in that queue, so a refused message can still be exported.
 */
export const FROZEN_MESSAGE =
  "This server is temporarily unavailable for changes while it moves to Aulora 2.0.";

/** The singleton is absent in normal operation, so this reads no document. */
export async function readFreezePhase(ctx: Pick<QueryCtx, "db">): Promise<FreezePhase> {
  const row = await ctx.db.query("bridgeFreeze").first();
  return row?.phase ?? "open";
}

/**
 * Reading the row inside the mutation is what makes the freeze exact: a write
 * that raced it either committed first or conflicts, retries and is refused.
 */
export async function assertNotFrozen(ctx: Pick<QueryCtx, "db">): Promise<void> {
  if ((await readFreezePhase(ctx)) === "frozen") {
    throw new ConvexError(FROZEN_MESSAGE);
  }
}

/** Calls stop at the first phase, so the drain can finish. */
export async function assertCallsOpen(ctx: Pick<QueryCtx, "db">): Promise<void> {
  if ((await readFreezePhase(ctx)) !== "open") {
    throw new ConvexError("Calls are paused while this server moves to Aulora 2.0.");
  }
}

/** Senders such as webhooks retry on 503. */
export function frozenResponse(): Response {
  return new Response(JSON.stringify({ error: "server_frozen", message: FROZEN_MESSAGE }), {
    status: 503,
    headers: {
      "content-type": "application/json",
      "cache-control": "no-store",
      "retry-after": "3600",
    },
  });
}

const FROZEN_AUTH_READS: ReadonlySet<string> = new Set([
  "/api/auth/get-session",
  "/api/auth/convex/token",
  "/api/auth/convex/jwks",
  "/api/auth/convex/.well-known/openid-configuration",
]);

/** Session checks a signed-in reader needs; sign-in and account changes stop. */
export function authReadAllowedWhileFrozen(request: Request): boolean {
  if (request.method === "OPTIONS") {
    return true;
  }
  return request.method === "GET" && FROZEN_AUTH_READS.has(new URL(request.url).pathname);
}
