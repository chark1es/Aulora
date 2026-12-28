import { paginationOptsValidator } from "convex/server";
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
 * The arguments match the component's, which checks `input` itself. The library
 * always sends the trigger handle and `select`, as `undefined` when unused, so
 * both are declared. `test/auth-freeze.test.ts` compares the two sets of names.
 */

type AuthWrite = "create" | "updateOne" | "updateMany" | "deleteOne" | "deleteMany";

const adapter = components.betterAuth.adapter;

/** A trigger handle: always sent, and set only when `auth.ts` defines a trigger. */
const triggerHandle = v.optional(v.string());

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
  trigger: string | undefined,
): Promise<void> {
  if ((await readFreezePhase(ctx)) === "frozen" && !allowedWhileFrozen(write, input?.model)) {
    throw new ConvexError(FROZEN_MESSAGE);
  }
  if (trigger !== undefined) {
    // Nobody has checked what a trigger may write during a freeze.
    throw new Error("Better Auth triggers are not supported; see convex/authWrites.ts");
  }
}

export const create = internalMutationWhileFrozen({
  args: {
    input: v.any(),
    select: v.optional(v.array(v.string())),
    onCreateHandle: triggerHandle,
  },
  handler: async (ctx, { onCreateHandle, ...write }): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "create", write.input, onCreateHandle);
    return await ctx.runMutation(adapter.create, write);
  },
});

export const updateOne = internalMutationWhileFrozen({
  args: { input: v.any(), onUpdateHandle: triggerHandle },
  handler: async (ctx, { onUpdateHandle, ...write }): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "updateOne", write.input, onUpdateHandle);
    return await ctx.runMutation(adapter.updateOne, write);
  },
});

export const updateMany = internalMutationWhileFrozen({
  args: {
    input: v.any(),
    paginationOpts: paginationOptsValidator,
    onUpdateHandle: triggerHandle,
  },
  handler: async (ctx, { onUpdateHandle, ...write }): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "updateMany", write.input, onUpdateHandle);
    return await ctx.runMutation(adapter.updateMany, write);
  },
});

export const deleteOne = internalMutationWhileFrozen({
  args: { input: v.any(), onDeleteHandle: triggerHandle },
  handler: async (ctx, { onDeleteHandle, ...write }): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "deleteOne", write.input, onDeleteHandle);
    return await ctx.runMutation(adapter.deleteOne, write);
  },
});

export const deleteMany = internalMutationWhileFrozen({
  args: {
    input: v.any(),
    paginationOpts: paginationOptsValidator,
    onDeleteHandle: triggerHandle,
  },
  handler: async (ctx, { onDeleteHandle, ...write }): Promise<unknown> => {
    await assertAuthWriteAllowed(ctx, "deleteMany", write.input, onDeleteHandle);
    return await ctx.runMutation(adapter.deleteMany, write);
  },
});
