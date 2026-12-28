import { ConvexError, v } from "convex/values";
import { components } from "./_generated/api";
import type { MutationCtx } from "./_generated/server";
import { FROZEN_MESSAGE, readFreezePhase } from "./lib/freeze";
import { internalMutationWhileFrozen } from "./lib/functions";

/**
 * Every write Better Auth makes. `auth.ts` gives the library these mutations in
 * place of its component's own, so each write reads the freeze row in the same
 * transaction that stores it. A request that began before the freeze therefore
 * cannot write after it, however long it runs.
 *
 * The component checks the arguments. Its trigger handles are not accepted
 * here, so adding a trigger to `auth.ts` fails at once instead of being ignored.
 */

type AuthWrite = "create" | "updateOne" | "updateMany" | "deleteOne" | "deleteMany";

const adapter = components.betterAuth.adapter;

/**
 * What a session check may still do on a frozen server: remove an expired
 * session and create a missing token signing key. The importer reads neither.
 */
function allowedWhileFrozen(write: AuthWrite, model: unknown): boolean {
  return (
    (model === "session" && (write === "deleteOne" || write === "deleteMany")) ||
    (model === "jwks" && write === "create")
  );
}

async function assertAuthWriteAllowed(
  ctx: MutationCtx,
  write: AuthWrite,
  input: { readonly model?: unknown } | undefined,
): Promise<void> {
  if ((await readFreezePhase(ctx)) === "frozen" && !allowedWhileFrozen(write, input?.model)) {
    throw new ConvexError(FROZEN_MESSAGE);
  }
}

export const create = internalMutationWhileFrozen({
  args: { input: v.any(), select: v.optional(v.any()) },
  handler: async (ctx, args): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "create", args.input);
    return await ctx.runMutation(adapter.create, args);
  },
});

export const updateOne = internalMutationWhileFrozen({
  args: { input: v.any() },
  handler: async (ctx, args): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "updateOne", args.input);
    return await ctx.runMutation(adapter.updateOne, args);
  },
});

export const updateMany = internalMutationWhileFrozen({
  args: { input: v.any(), paginationOpts: v.any() },
  handler: async (ctx, args): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "updateMany", args.input);
    return await ctx.runMutation(adapter.updateMany, args);
  },
});

export const deleteOne = internalMutationWhileFrozen({
  args: { input: v.any() },
  handler: async (ctx, args): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "deleteOne", args.input);
    return await ctx.runMutation(adapter.deleteOne, args);
  },
});

export const deleteMany = internalMutationWhileFrozen({
  args: { input: v.any(), paginationOpts: v.any() },
  handler: async (ctx, args): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "deleteMany", args.input);
    return await ctx.runMutation(adapter.deleteMany, args);
  },
});
