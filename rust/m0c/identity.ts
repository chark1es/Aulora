// Installed only in the disposable archive of the tag. Admin-only test fixture.

import { Permission } from "@aulora/core";
import { ConvexError, v } from "convex/values";
import { jwtVerify } from "jose";
import { components, internal } from "./_generated/api";
import { internalAction, internalMutation } from "./_generated/server";
import { createAuth } from "./auth";
import { pruneExpiredBans } from "./lib/bans";
import { requireChannelAccessForUser } from "./lib/channels";
import { adjustMemberCount } from "./lib/memberCount";
import { syncMemberRoles } from "./lib/memberRoles";
import { loadPermissionContext, workspacePermissions } from "./lib/permissions";
import { openBytes, openString, sealBytes, sealString } from "./lib/sse";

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
    await ctx.db.insert("roles", {
      name: "administrator",
      permissions: Permission.Administrator,
      position: 2,
      hoisted: false,
      mentionable: false,
    });
    return Date.now();
  },
});

// Supply the deterministic profile at Better Auth's OAuth adapter boundary.
export const linked = internalAction({
  args: { token: v.string() },
  handler: async (ctx, { token }) => {
    const secret = process.env.OIDC_CLIENT_SECRET;
    if (
      !secret ||
      process.env.OIDC_DISPLAY_NAME !== "Ridgeline" ||
      process.env.OIDC_ISSUER !== "https://oidc.example.test"
    )
      throw Error("invalid provider");
    const { payload } = await jwtVerify(token, new TextEncoder().encode(secret), {
      algorithms: ["HS256"],
      issuer: process.env.OIDC_ISSUER,
      audience: "identity",
      requiredClaims: ["sub", "iat", "exp"],
    });
    const { name, email, sub: subject } = payload;
    if (
      payload.email_verified !== true ||
      typeof name !== "string" ||
      typeof email !== "string" ||
      !subject
    )
      throw Error("invalid profile");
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

export const owners = internalMutation({
  args: { owners: v.array(v.string()) },
  handler: async (ctx, { owners }) => {
    const server = await ctx.db.query("server").unique();
    if (!server) throw Error("missing workspace");
    await ctx.db.patch(server._id, { ownerId: owners[0], ownerIds: owners });
  },
});

export const prune = internalMutation({
  args: { userId: v.string() },
  handler: async (ctx, { userId }) => {
    const prior = await ctx.db.query("bans")
      .withIndex("by_user", (q) => q.eq("userId", userId)).unique();
    if (!prior || await pruneExpiredBans(ctx, userId) || await ctx.db.get(prior._id))
      throw Error("temporary ban was not pruned");
  },
});

// Simulate stale grants on a banned identity to isolate the download ban gate.
export const staleMembership = internalMutation({
  args: { userId: v.string(), channelId: v.id("channels") },
  handler: async (ctx, { userId, channelId }) => {
    if (!(await pruneExpiredBans(ctx, userId))) throw Error("expected an active ban");
    const roleIds = ["@everyone", "moderator"];
    const joinedAt = Date.now();
    await ctx.db.insert("members", { userId, roleIds, joinedAt });
    await adjustMemberCount(ctx, 1);
    await syncMemberRoles(ctx, userId, roleIds, joinedAt);
    await ctx.db.insert("channelMembers", { channelId, userId, joinedAt });
  },
});

export const factorShape = internalMutation({
  args: { userId: v.string(), update: v.union(
    v.object({ verified: v.null() }),
    v.object({ failedVerificationCount: v.number(), lockedUntil: v.number() }),
  ) },
  handler: async (ctx, { userId, update }) => {
    await ctx.runMutation(components.betterAuth.adapter.updateOne, {
      input: { model: "twoFactor", where: [{ field: "userId", value: userId }], update },
    });
  },
});

const roleAdmin = {
  targetType: "role" as const,
  targetId: "moderator",
  allow: Permission.Administrator,
  deny: 0n,
};

export const resources = internalMutation({
  args: {
    implicit: v.string(),
    moderator: v.string(),
    privateDeny: v.string(),
    nonmember: v.string(),
    readers: v.array(v.string()),
    denied: v.array(v.string()),
    removed: v.array(v.string()),
    noView: v.string(),
    categoryAdmin: v.string(),
    channelAdmin: v.string(),
  },
  handler: async (ctx, args) => {
    const { implicit, readers, denied, removed, noView, categoryAdmin, channelAdmin } = args;
    const member = await ctx.db.query("members")
      .withIndex("by_user", (q) => q.eq("userId", implicit)).unique();
    if (!member) throw Error("missing implicit reader");
    await ctx.db.patch(member._id, { roleIds: [] });
    await syncMemberRoles(ctx, implicit, [], member.joinedAt);
    const categoryId = await ctx.db.insert("categories", {
      name: "Category",
      position: 0,
      overrides: [
        { ...roleAdmin, allow: roleAdmin.allow | Permission.SendMessages },
        override(categoryAdmin, Permission.Administrator, 0n),
        { targetType: "role", targetId: "@everyone", allow: 0n, deny: 4096n },
        ...denied.map((id) => override(id, 4096n, 0n)),
      ],
    });
    const channel = await ctx.db.insert("channels", {
      kind: "text",
      categoryId,
      archived: false,
      overrides: [
        override(readers[0], 0n, 4096n),
        override(args.moderator, 0n, Permission.SendMessages),
        override(args.nonmember, Permission.SendMessages, 0n),
        override(channelAdmin, Permission.Administrator, 0n),
        override(noView, 0n, Permission.ViewChannel),
        ...denied.map((id) => override(id, 0n, 4096n)),
      ],
    });
    const deleted = await ctx.db.insert("categories", { name: "Removed", position: 1, overrides: [] });
    await ctx.db.delete(deleted);
    const restricted = await ctx.db.insert("channels", {
      kind: "text",
      private: true,
      categoryId: deleted,
      archived: false,
      overrides: [
        { ...roleAdmin, deny: Permission.ViewChannel },
        override(args.privateDeny, 0n, Permission.ViewChannel),
      ],
    });
    for (const userId of [...readers, ...removed])
      await ctx.db.insert("channelMembers", {
        channelId: restricted,
        userId,
        joinedAt: Date.now(),
      });
    return { channel, restricted };
  },
});

const payload = {
  version: v.string(),
  plain: v.string(),
  channelId: v.id("channels"),
  authorId: v.string(),
};
async function sha(bytes: Uint8Array<ArrayBuffer>) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(hash, (b) => b.toString(16).padStart(2, "0")).join("");
}

function options(version: string) {
  const { AULORA_ENCRYPTION_KEY } = process.env;
  if (!AULORA_ENCRYPTION_KEY) throw Error("missing fixture key");
  return {
    env: {
      AULORA_ENCRYPTION_KEY,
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
    const id = await ctx.runMutation(internal.identity.insertFile, {
      storageId,
      sealedStorageId,
      channelId,
      uploaderId: authorId,
      sizeBytes: bytes.length,
      keyVersion: version,
    });
    const stored = await ctx.storage.get(storageId);
    if (!stored) throw Error("missing object");
    const restored = await openBytes(
      { scope: "file.bytes", recordId: sealedStorageId },
      new Uint8Array(await stored.arrayBuffer()),
      options(version),
    );
    return { id, digest: await sha(restored) };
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
    const id = await ctx.db.insert("messages", {
      authorId,
      channelId,
      ciphertext,
      attachmentIds,
      mentionUserIds: [],
    });
    const restored = await openString(
      { scope: "message", recordId: channelId },
      ciphertext,
      options(version),
    );
    return { id, digest: await sha(new TextEncoder().encode(restored)) };
  },
});

// Each mutation executes afresh, including writes that prune expired bans.
export const judge = internalMutation({
  args: { userId: v.string(), group: v.string(), channelId: v.id("channels") },
  handler: async (ctx, { userId, group, channelId }) => {
    const at = Date.now();
    if (group === "ban") return { at, allow: !(await pruneExpiredBans(ctx, userId)) };
    try {
      if (group === "role") {
        const bits = workspacePermissions(await loadPermissionContext(ctx, userId));
        return { at, allow: (bits & Permission.ManageRoles) !== 0n };
      }
      const bit = group === "override" ? Permission.SendMessages : Permission.ViewChannel;
      await requireChannelAccessForUser(ctx, userId, channelId, bit);
      return { at, allow: true };
    } catch (error) {
      if (
        !(error instanceof ConvexError) ||
        !["Not a channel member", "Missing permission", "Not a member of this workspace"].includes(error.data)
      )
        throw error;
      return { at, allow: false };
    }
  },
});

// Read the actual tagged mutation results, including the soft-deleted reply
// and the sealed empty system message that messages:pin creates.
export const history = internalMutation({
  args: { root: v.id("messages"), reply: v.id("messages"), thread: v.id("messages") },
  handler: async (ctx, { root, reply, thread }) => {
    const notice = await ctx.db.query("messages")
      .filter((q) => q.eq(q.field("systemTargetId"), root)).unique();
    if (notice?.systemKind !== "pin") throw Error("missing pin notice");
    const result = [];
    for (const id of [root, reply, thread, notice._id]) {
      const row = await ctx.db.get(id);
      if (!row) throw Error("missing history");
      const plain = await openString(
        { scope: "message", recordId: row.channelId },
        row.ciphertext,
      );
      const times = {
        ...(row.deletedAt !== undefined && { deletedAt: row.deletedAt }),
        ...(row.editedAt !== undefined && { editedAt: row.editedAt }),
        ...(row.pinnedAt !== undefined && { pinnedAt: row.pinnedAt }),
      };
      result.push({ id, times, digest: await sha(new TextEncoder().encode(plain)) });
    }
    return result;
  },
});
