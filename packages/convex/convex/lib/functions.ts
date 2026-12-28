/**
 * Function builders every module uses instead of `_generated/server`.
 *
 * They add one check: while the 2.0 cutover freeze is on, mutations, actions and
 * HTTP routes are refused (see `freeze.ts`). `test/freeze-coverage.test.ts` calls
 * every function and route on a frozen server and fails on a new open one. The
 * `…WhileFrozen` builders skip the check. They are only for work that stores
 * nothing (discovery, downloads, priming the key cache) and for `authWrites.ts`,
 * which makes the same check itself with two exceptions.
 *
 * An action the scheduler starts uses `jobAction`, which waits instead.
 */
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { internal } from "../_generated/api";
import {
  type ActionCtx,
  type MutationCtx,
  action as rawAction,
  httpAction as rawHttpAction,
  internalAction as rawInternalAction,
  internalMutation as rawInternalMutation,
  mutation as rawMutation,
} from "../_generated/server";
import { type ActionPhase, assertNotFrozen, FROZEN_MESSAGE, frozenResponse } from "./freeze";

export {
  type ActionCtx,
  internalQuery,
  type MutationCtx,
  type QueryCtx,
  query,
} from "../_generated/server";

type Handler<Ctx> = (ctx: Ctx, args: unknown) => unknown;

interface Definition<Ctx> {
  readonly handler: Handler<Ctx>;
}

/** Keeps the builder's own type, so argument and return inference is unchanged. */
function guarded<Ctx, Builder>(builder: Builder, check: (ctx: Ctx) => Promise<void>): Builder {
  const build = builder as unknown as (definition: Definition<Ctx>) => unknown;
  return ((given: Definition<Ctx> | Handler<Ctx>) => {
    // Convex also accepts the handler alone, as in `mutation(async (ctx) => …)`.
    const definition = typeof given === "function" ? { handler: given } : given;
    return build({
      ...definition,
      handler: async (ctx, args) => {
        await check(ctx);
        return await definition.handler(ctx, args);
      },
    });
  }) as unknown as Builder;
}

async function actionPhase(ctx: ActionCtx): Promise<ActionPhase> {
  const phase: ActionPhase = await ctx.runQuery(internal.bridge.phase, {});
  return phase;
}

async function assertActionAllowed(ctx: ActionCtx): Promise<void> {
  if ((await actionPhase(ctx)) === "frozen") {
    throw new ConvexError(FROZEN_MESSAGE);
  }
}

export const mutation: typeof rawMutation = guarded<MutationCtx, typeof rawMutation>(
  rawMutation,
  assertNotFrozen,
);
export const internalMutation: typeof rawInternalMutation = guarded<
  MutationCtx,
  typeof rawInternalMutation
>(rawInternalMutation, assertNotFrozen);
export const action: typeof rawAction = guarded<ActionCtx, typeof rawAction>(
  rawAction,
  assertActionAllowed,
);
export const internalAction: typeof rawInternalAction = guarded<
  ActionCtx,
  typeof rawInternalAction
>(rawInternalAction, assertActionAllowed);

const DEFER_MS = 60_000;

/**
 * Builds an action that the scheduler starts, by its own name. While jobs are
 * paused or the server is frozen it goes back to the scheduler before doing
 * anything, so its work is neither lost nor done twice. `bridge.ts` then holds
 * it with the other pending jobs. A refusal would not do: Convex never retries
 * an action, and one cut short may already have sent its push or email.
 *
 * Don't use it for a cron's target. The cron repeats that anyway, and each run
 * would leave a job behind on a frozen server.
 */
export function jobAction(name: string): typeof rawInternalAction {
  const build = rawInternalAction as unknown as (definition: Definition<ActionCtx>) => unknown;
  return ((definition: Definition<ActionCtx>) =>
    build({
      ...definition,
      handler: async (ctx, args) => {
        const phase = await actionPhase(ctx);
        if (phase === "pausing" || phase === "frozen") {
          await ctx.scheduler.runAfter(
            DEFER_MS,
            makeFunctionReference<"action">(name),
            args as Record<string, unknown>,
          );
          return null;
        }
        return await definition.handler(ctx, args);
      },
    })) as unknown as typeof rawInternalAction;
}

export const httpAction: typeof rawHttpAction = (handler) =>
  rawHttpAction(async (ctx, request) =>
    (await actionPhase(ctx)) === "frozen" ? frozenResponse() : await handler(ctx, request),
  );

export const actionWhileFrozen: typeof rawAction = rawAction;
export const internalMutationWhileFrozen: typeof rawInternalMutation = rawInternalMutation;
export const internalActionWhileFrozen: typeof rawInternalAction = rawInternalAction;
export const httpActionWhileFrozen: typeof rawHttpAction = rawHttpAction;
