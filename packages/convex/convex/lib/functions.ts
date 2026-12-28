/**
 * Function builders every module uses instead of `_generated/server`.
 *
 * They add one check: while the 2.0 cutover freeze is on, mutations, actions and
 * HTTP routes are refused (see `freeze.ts`). `test/freeze-coverage.test.ts` calls
 * every function and route on a frozen server and fails on a new open one. The
 * `…WhileFrozen` builders skip the check and are only for work that stores
 * nothing: discovery, downloads and priming the key cache.
 */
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
import { assertNotFrozen, FROZEN_MESSAGE, type FreezePhase, frozenResponse } from "./freeze";

export {
  type ActionCtx,
  internalQuery,
  type MutationCtx,
  type QueryCtx,
  query,
} from "../_generated/server";

interface Definition<Ctx> {
  readonly handler: (ctx: Ctx, args: unknown) => unknown;
}

/** Keeps the builder's own type, so argument and return inference is unchanged. */
function guarded<Ctx, Builder>(builder: Builder, check: (ctx: Ctx) => Promise<void>): Builder {
  const build = builder as unknown as (definition: Definition<Ctx>) => unknown;
  return ((definition: Definition<Ctx>) =>
    build({
      ...definition,
      handler: async (ctx, args) => {
        await check(ctx);
        return await definition.handler(ctx, args);
      },
    })) as unknown as Builder;
}

async function actionPhase(ctx: ActionCtx): Promise<FreezePhase> {
  const phase: FreezePhase = await ctx.runQuery(internal.bridge.phase, {});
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
export const httpAction: typeof rawHttpAction = (handler) =>
  rawHttpAction(async (ctx, request) =>
    (await actionPhase(ctx)) === "frozen" ? frozenResponse() : await handler(ctx, request),
  );

export const actionWhileFrozen: typeof rawAction = rawAction;
export const internalActionWhileFrozen: typeof rawInternalAction = rawInternalAction;
export const httpActionWhileFrozen: typeof rawHttpAction = rawHttpAction;
