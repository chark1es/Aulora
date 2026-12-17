// Installed only in the disposable archive of the tag. Admin-only test fixture.
import { internalAction, internalMutation } from "./_generated/server";
import { internal } from "./_generated/api";
import { v, ConvexError } from "convex/values";
import { Permission } from "@aulora/core";
import { createAuth } from "./auth";
import { sealBytes, sealString } from "./lib/sse";
import { requireChannelAccessForUser } from "./lib/channels";
import { loadPermissionContext, workspacePermissions } from "./lib/permissions";
import { pruneExpiredBans } from "./lib/bans";

export const clock = internalMutation({ args: {}, handler: async () => Date.now() });

export const initialize = internalMutation({
  args: {},
  handler: async (ctx) => {
    if (await ctx.db.query("server").first()) throw Error("not empty");
    await ctx.db.insert("server", {
      name: "Identity",
      iconSeed: "identity",
      ownerId: "",
      settings: { signupEnabled: true, inviteOnly: false, allowedEmailDomains: ["example.test"] },
    });
    for (const [position, key, permissions] of [
      [0, "@everyone", 1n],
      [1, "moderator", 4n],
    ] as const) {
      await ctx.db.insert("roles", {
        key,
        name: key,
        position,
        permissions,
        hoisted: false,
        mentionable: false,
      });
    }
    return Date.now();
  },
});

// Supply the deterministic profile at Better Auth's OAuth adapter boundary.
export const linked = internalAction({
  args: { name: v.string(), email: v.string(), subject: v.string() },
  handler: async (ctx, { name, email, subject }) => {
    const { internalAdapter } = await createAuth(ctx).$context;
    const { user } = await internalAdapter.createOAuthUser(
      { name, email, emailVerified: true },
      { providerId: "oidc", accountId: subject },
    );
    return user.id;
  },
});

const override = (targetId: string, allow: bigint, deny: bigint) => ({
  targetType: "member" as const,
  targetId,
  allow,
  deny,
});

export const resources = internalMutation({
  args: { owners: v.array(v.string()), readers: v.array(v.string()), denied: v.array(v.string()) },
  handler: async (ctx, { owners, readers, denied }) => {
    const server = await ctx.db.query("server").unique();
    if (!server) throw Error("missing workspace");
    await ctx.db.patch(server._id, { ownerId: owners[0], ownerIds: owners });
    const categoryId = await ctx.db.insert("categories", {
      name: "Category",
      position: 0,
      overrides: [...readers.slice(0, 10), ...denied].map((id) => override(id, 4096n, 0n)),
    });
    const channel = await ctx.db.insert("channels", {
      kind: "text",
      categoryId,
      archived: false,
      overrides: [
        ...readers.slice(10).map((id) => override(id, 4096n, 0n)),
        ...denied.map((id) => override(id, 0n, 4096n)),
      ],
    });
    const restricted = await ctx.db.insert("channels", {
      kind: "text",
      private: true,
      archived: false,
      overrides: [],
    });
    for (const userId of readers)
      await ctx.db.insert("channelMembers", {
        channelId: restricted,
        userId,
        joinedAt: Date.now(),
      });
    return { channel, restricted };
  },
});

export const ban = internalMutation({
  args: {
    actorId: v.string(),
    userId: v.string(),
    reason: v.string(),
    at: v.number(),
    expiresAt: v.optional(v.number()),
  },
  handler: async (ctx, args) => ctx.db.insert("bans", args),
});

const payload = {
  version: v.string(),
  plain: v.string(),
  channelId: v.id("channels"),
  authorId: v.string(),
};
function options(version: string) {
  return {
    env: {
      AULORA_ENCRYPTION_KEY: process.env.AULORA_ENCRYPTION_KEY,
      AULORA_ENCRYPTION_KEY_VERSION: version,
    },
  };
}

export const file = internalAction({
  args: payload,
  handler: async (ctx, { version, plain, channelId, authorId }) => {
    const bytes = new TextEncoder().encode(plain);
    const sealedStorageId = await ctx.storage.store(new Blob([bytes]));
    const sealed = await sealBytes(
      { scope: "file.bytes", recordId: sealedStorageId },
      bytes,
      options(version),
    );
    const storageId = await ctx.storage.store(new Blob([sealed]));
    await ctx.storage.delete(sealedStorageId);
    return ctx.runMutation(internal.identity.insertFile, {
      storageId,
      sealedStorageId,
      channelId,
      uploaderId: authorId,
      sizeBytes: bytes.length,
      keyVersion: version,
    });
  },
});

export const insertFile = internalMutation({
  args: {
    storageId: v.id("_storage"),
    sealedStorageId: v.id("_storage"),
    channelId: v.id("channels"),
    uploaderId: v.string(),
    sizeBytes: v.number(),
    keyVersion: v.string(),
  },
  handler: async (ctx, args) => ctx.db.insert("files", args),
});

export const body = internalMutation({
  args: { ...payload, attachmentIds: v.array(v.id("files")) },
  handler: async (ctx, { plain, version, channelId, authorId, attachmentIds }) => {
    const ciphertext = await sealString(
      { scope: "message", recordId: channelId },
      plain,
      options(version),
    );
    return ctx.db.insert("messages", {
      authorId,
      channelId,
      ciphertext,
      attachmentIds,
      mentionUserIds: [],
    });
  },
});

// Each mutation executes afresh, including writes that prune expired bans.
export const judge = internalMutation({
  args: { userId: v.string(), group: v.string(), channelId: v.id("channels") },
  handler: async (ctx, { userId, group, channelId }) => {
    const at = Date.now();
    if (group === "ban") return { at, allow: !(await pruneExpiredBans(ctx, userId)) };
    if (group === "role") {
      const bits = workspacePermissions(await loadPermissionContext(ctx, userId));
      return { at, allow: (bits & Permission.ManageRoles) !== 0n };
    }
    try {
      const bit = group === "override" ? Permission.SendMessages : Permission.ViewChannel;
      await requireChannelAccessForUser(ctx, userId, channelId, bit);
      return { at, allow: true };
    } catch (error) {
      if (
        !(error instanceof ConvexError) ||
        !["Not a channel member", "Missing permission"].includes(error.data)
      )
        throw error;
      return { at, allow: false };
    }
  },
});
