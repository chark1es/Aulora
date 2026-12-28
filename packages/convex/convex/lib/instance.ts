import { ConvexError } from "convex/values";
import type { Doc } from "../_generated/dataModel";
import type { MutationCtx, QueryCtx } from "../_generated/server";
import { requireAuth } from "./auth";
import type { AuthProviderToggles } from "./env";
import { isOwner } from "./owners";

/**
 * Instance-admin authority. The operator account created by first-run setup is
 * the workspace owner; only that account manages instance-level settings (auth
 * providers, storage quotas, backups, push relay). The workspace `@everyone`
 * roles never grant this.
 */

type ReadCtx = QueryCtx | MutationCtx;

export interface InstanceSettingsValues {
  readonly storageQuotaBytes: number;
  readonly maxUploadBytes: number;
  readonly pushRelayEnabled: boolean;
  readonly pushRelayUrl: string | null;
  readonly serverId: string | null;
  readonly backupsEnabled: boolean;
  readonly backupsChangedAt: number | null;
  readonly authProviders: AuthProviderToggles | null;
}

/** Total storage quota in bytes; 0 means unlimited. */
export const DEFAULT_STORAGE_QUOTA_BYTES = 0;
/** Largest single upload; 25 MiB mirrors the client default. */
export const DEFAULT_MAX_UPLOAD_BYTES = 25 * 1024 * 1024;
export const MIN_MAX_UPLOAD_BYTES = 1024;
/** Larger values stop fitting safely in a JS number after arithmetic. */
export const MAX_QUOTA_BYTES = Number.MAX_SAFE_INTEGER;

export const DEFAULT_INSTANCE_SETTINGS: InstanceSettingsValues = {
  storageQuotaBytes: DEFAULT_STORAGE_QUOTA_BYTES,
  maxUploadBytes: DEFAULT_MAX_UPLOAD_BYTES,
  pushRelayEnabled: false,
  pushRelayUrl: null,
  serverId: null,
  backupsEnabled: true,
  backupsChangedAt: null,
  authProviders: null,
};

export interface InstanceAdmin {
  readonly userId: string;
  readonly server: Doc<"server">;
}

/** Throws unless the caller is one of the workspace owners. */
export async function requireInstanceAdmin(ctx: ReadCtx): Promise<InstanceAdmin> {
  const { userId } = await requireAuth(ctx);
  const server = await ctx.db.query("server").first();
  if (server === null) {
    throw new ConvexError("Workspace is not initialized");
  }
  if (!isOwner(server, userId)) {
    throw new ConvexError("Instance admin only");
  }
  return { userId, server };
}

/** Reads the singleton settings row, filling in defaults when absent. */
export async function loadInstanceSettings(ctx: ReadCtx): Promise<InstanceSettingsValues> {
  const row = await ctx.db.query("instanceSettings").first();
  if (row === null) {
    return DEFAULT_INSTANCE_SETTINGS;
  }
  return {
    storageQuotaBytes: row.storageQuotaBytes,
    maxUploadBytes: row.maxUploadBytes,
    pushRelayEnabled: row.pushRelayEnabled,
    pushRelayUrl: row.pushRelayUrl ?? null,
    serverId: row.serverId ?? null,
    backupsEnabled: row.backupsEnabled,
    backupsChangedAt: row.backupsChangedAt ?? null,
    authProviders: row.authProviders ?? null,
  };
}

/** The maintained overview counters; an `undefined` field means "not backfilled". */
export interface InstanceCounters {
  readonly fileCount: number | undefined;
  readonly fileBytes: number | undefined;
  readonly channelCount: number | undefined;
  readonly deviceCount: number | undefined;
}

/** Reads the maintained overview counters from the singleton settings row. */
export async function loadInstanceCounters(ctx: ReadCtx): Promise<InstanceCounters> {
  const row = await ctx.db.query("instanceSettings").first();
  return {
    fileCount: row?.fileCount,
    fileBytes: row?.fileBytes,
    channelCount: row?.channelCount,
    deviceCount: row?.deviceCount,
  };
}

export interface InstanceCounterDelta {
  readonly files?: number;
  readonly fileBytes?: number;
  readonly channels?: number;
  readonly devices?: number;
}

/**
 * Adjusts the maintained overview counters. Each field is only patched once it
 * has been backfilled; an absent field stays absent so readers fall back to a
 * bounded scan (see {@link backfillInstanceCounters}). A no-op without a
 * settings row or a zero delta.
 */
export async function adjustInstanceCounters(
  ctx: MutationCtx,
  delta: InstanceCounterDelta,
): Promise<void> {
  if (
    (delta.files ?? 0) === 0 &&
    (delta.fileBytes ?? 0) === 0 &&
    (delta.channels ?? 0) === 0 &&
    (delta.devices ?? 0) === 0
  ) {
    return;
  }
  const row = await ctx.db.query("instanceSettings").first();
  if (row === null) {
    return;
  }
  const patch: {
    fileCount?: number;
    fileBytes?: number;
    channelCount?: number;
    deviceCount?: number;
  } = {};
  if (delta.files !== undefined && row.fileCount !== undefined) {
    patch.fileCount = Math.max(0, row.fileCount + delta.files);
  }
  if (delta.fileBytes !== undefined && row.fileBytes !== undefined) {
    patch.fileBytes = Math.max(0, row.fileBytes + delta.fileBytes);
  }
  if (delta.channels !== undefined && row.channelCount !== undefined) {
    patch.channelCount = Math.max(0, row.channelCount + delta.channels);
  }
  if (delta.devices !== undefined && row.deviceCount !== undefined) {
    patch.deviceCount = Math.max(0, row.deviceCount + delta.devices);
  }
  if (Object.keys(patch).length > 0) {
    await ctx.db.patch(row._id, patch);
  }
}

/**
 * Largest single upload from the deployment environment, or the built-in
 * default when `UPLOAD_MAX_BYTES` is unset or invalid. This is only a fallback:
 * once an operator saves the storage settings, the stored value wins.
 */
export function envMaxUploadBytes(): number {
  const configured = Number(process.env.UPLOAD_MAX_BYTES);
  return Number.isFinite(configured) && configured > 0 ? configured : DEFAULT_MAX_UPLOAD_BYTES;
}

/**
 * The effective per-upload cap: the operator-configured
 * `instanceSettings.maxUploadBytes` when the singleton row exists, otherwise
 * the `UPLOAD_MAX_BYTES` env fallback / `DEFAULT_MAX_UPLOAD_BYTES`. Upload
 * enforcement (`files.authorizeUpload`) and `server.publicConfig` both read
 * this, so the admin setting is the single source of truth once saved.
 */
export async function effectiveMaxUploadBytes(ctx: ReadCtx): Promise<number> {
  const row = await ctx.db.query("instanceSettings").first();
  return row === null ? envMaxUploadBytes() : row.maxUploadBytes;
}

/** Writes the singleton settings row, inserting it on first save. */
export async function saveInstanceSettings(
  ctx: MutationCtx,
  patch: Partial<InstanceSettingsValues>,
): Promise<InstanceSettingsValues> {
  const current = await loadInstanceSettings(ctx);
  const next: InstanceSettingsValues = { ...current, ...patch };
  const row = await ctx.db.query("instanceSettings").first();
  if (row === null) {
    await ctx.db.insert("instanceSettings", {
      storageQuotaBytes: next.storageQuotaBytes,
      maxUploadBytes: next.maxUploadBytes,
      pushRelayEnabled: next.pushRelayEnabled,
      ...(next.pushRelayUrl !== null ? { pushRelayUrl: next.pushRelayUrl } : {}),
      ...(next.serverId !== null ? { serverId: next.serverId } : {}),
      backupsEnabled: next.backupsEnabled,
      ...(next.backupsChangedAt !== null ? { backupsChangedAt: next.backupsChangedAt } : {}),
      ...(next.authProviders !== null ? { authProviders: next.authProviders } : {}),
    });
  } else {
    await ctx.db.patch(row._id, {
      storageQuotaBytes: next.storageQuotaBytes,
      maxUploadBytes: next.maxUploadBytes,
      pushRelayEnabled: next.pushRelayEnabled,
      pushRelayUrl: next.pushRelayUrl ?? undefined,
      serverId: next.serverId ?? undefined,
      backupsEnabled: next.backupsEnabled,
      backupsChangedAt: next.backupsChangedAt ?? undefined,
      authProviders: next.authProviders ?? undefined,
    });
  }
  return next;
}

/** Validates a storage quota: a non-negative integer of safe size. */
export function validateStorageQuotaBytes(value: number): void {
  if (!Number.isInteger(value) || value < 0 || value > MAX_QUOTA_BYTES) {
    throw new ConvexError("Storage quota must be a non-negative integer in bytes");
  }
}

/** Validates a per-upload cap against the total quota. */
export function validateMaxUploadBytes(value: number, quotaBytes: number): void {
  if (!Number.isInteger(value) || value < MIN_MAX_UPLOAD_BYTES || value > MAX_QUOTA_BYTES) {
    throw new ConvexError("Max upload must be an integer of at least 1 KiB");
  }
  if (quotaBytes > 0 && value > quotaBytes) {
    throw new ConvexError("Max upload cannot exceed the storage quota");
  }
}

/** Validates and normalizes a push relay URL, or `null` to clear it. */
export function normalizePushRelayUrl(value: string | null | undefined): string | null {
  if (value === null || value === undefined) {
    return null;
  }
  const trimmed = value.trim();
  if (trimmed.length === 0) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new ConvexError("Push relay URL must be an absolute http(s) URL");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new ConvexError("Push relay URL must be an absolute http(s) URL");
  }
  return parsed.toString().replace(/\/$/, "");
}
