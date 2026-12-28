import { ConvexError, v } from "convex/values";
import type { QueryCtx } from "./_generated/server";
import { writeAudit } from "./lib/audit";
import { backupHistory, backupProblem, lastNightOn, nightlyOff } from "./lib/backupHistory";
import { parseEmailConfig } from "./lib/email";
import {
  API_VERSION,
  AULORA_VERSION,
  getEncryptionSettings,
  getOidcSettings,
  getPublicAuthConfig,
  hasOtherSignInProvider,
  SOCIAL_PROVIDER_DEFINITIONS,
} from "./lib/env";
import { OIDC_REQUIRED_ENV_KEYS } from "./lib/envCatalog";
import { envLookup, isEnvValueSet, loadEffectiveEnv } from "./lib/envOverrides";
import { internalQuery, mutation, query } from "./lib/functions";
import {
  loadInstanceCounters,
  loadInstanceSettings,
  normalizePushRelayUrl,
  requireInstanceAdmin,
  saveInstanceSettings,
  validateMaxUploadBytes,
  validateStorageQuotaBytes,
} from "./lib/instance";
import { licenseStatus, maskLicenseKey } from "./lib/license";
import { ownerIdsOf } from "./lib/owners";
import { encryptionConfigured } from "./lib/sse";

/**
 * Instance admin surface: read-only status plus the storage, push-relay and
 * backup knobs. Every function requires the operator (workspace owner) account.
 * Secrets (OIDC client secret, relay token, backup token) are reported only as
 * booleans and never returned. Values that come from the deployment environment
 * are never echoed either, secret or not; only UI-saved non-secrets from the
 * Environment section are readable back.
 */

function nonEmpty(value: string | undefined): boolean {
  return value !== undefined && value.trim().length > 0;
}

/**
 * Upper bound on rows read per table when the admin overview falls back to a
 * scan (only before `backfillInstanceCounters` has seeded the maintained
 * counters). Instances above the cap see a saturated count / approximate
 * `usedBytes` until they run the backfill.
 */
const OVERVIEW_SCAN_LIMIT = 5000;

type Env = Record<string, string | undefined>;

/**
 * Public-safe encryption status. Reads the key-version registry for the active
 * version and the EKM settings for provider/enabled; never returns a secret.
 */
async function encryptionStatus(ctx: QueryCtx, env: Env) {
  const settings = getEncryptionSettings(env);
  const versions = await ctx.db.query("encryptionKeys").collect();
  const active = versions.find((row) => row.status === "active");
  return {
    mode: settings.mode,
    enabled: settings.enabled,
    provider: settings.provider,
    keyVersion: active?.keyVersion ?? settings.keyVersion,
    configured: encryptionConfigured(env),
  };
}

/** Storage quotas, relay target and backup policy, plus where secrets live. */
export const settings = query({
  args: {},
  handler: async (ctx) => {
    const { server } = await requireInstanceAdmin(ctx);
    const settings = await loadInstanceSettings(ctx);
    const env = process.env;
    return {
      name: server.name,
      ownerId: server.ownerId,
      ownerIds: ownerIdsOf(server),
      version: AULORA_VERSION,
      settings,
      // The relay token and backup token live only in the deployment env.
      pushRelayConfigured: nonEmpty(env.PUSH_RELAY_URL) && nonEmpty(env.PUSH_RELAY_TOKEN),
      backupRunnerConfigured: nonEmpty(env.BACKUP_TOKEN),
      encryption: await encryptionStatus(ctx, env),
    };
  },
});

/**
 * OIDC summary for the admin overview. Values are echoed back only when every
 * required variable was saved in the UI; environment-sourced values are never
 * returned, so the owner cannot read the deployment's OIDC configuration.
 */
function overviewOidc(env: Env, applied: ReadonlySet<string>) {
  const oidc = getOidcSettings(env);
  if (oidc === null) {
    return null;
  }
  const uiManaged = OIDC_REQUIRED_ENV_KEYS.every((key) => applied.has(key));
  if (!uiManaged) {
    return { source: "environment" as const };
  }
  return {
    source: "ui" as const,
    displayName: oidc.displayName,
    issuer: oidc.issuer,
    discoveryUrl: oidc.discoveryUrl,
    scopes: [...oidc.scopes],
  };
}

/** Mail summary; env-sourced provider/from values are never echoed back. */
async function overviewEmail(ctx: QueryCtx, env: Env) {
  const settings = await ctx.db.query("emailSettings").first();
  const fallback = parseEmailConfig(env);
  return {
    provider: settings?.provider ?? "none",
    from: settings?.from ?? "",
    configured: settings !== null || fallback.provider !== "none",
  };
}

/** One-screen overview for the instance admin panel. */
export const overview = query({
  args: {},
  handler: async (ctx) => {
    const { server } = await requireInstanceAdmin(ctx);
    const { env, applied } = await loadEffectiveEnv(ctx);
    const settings = await loadInstanceSettings(ctx);

    // Prefer the maintained counters. Before `backfillInstanceCounters` runs
    // they are absent, so fall back to a bounded scan that saturates at
    // OVERVIEW_SCAN_LIMIT rather than collecting every row.
    const counters = await loadInstanceCounters(ctx);
    const files =
      counters.fileCount === undefined || counters.fileBytes === undefined
        ? await ctx.db.query("files").take(OVERVIEW_SCAN_LIMIT)
        : null;
    const usedBytes =
      counters.fileBytes ?? (files ?? []).reduce((total, file) => total + file.sizeBytes, 0);
    const fileCount = counters.fileCount ?? files?.length ?? 0;
    const memberCount =
      server.memberCount ?? (await ctx.db.query("members").take(OVERVIEW_SCAN_LIMIT)).length;
    const channelCount =
      counters.channelCount ?? (await ctx.db.query("channels").take(OVERVIEW_SCAN_LIMIT)).length;
    const deviceCount =
      counters.deviceCount ?? (await ctx.db.query("devices").take(OVERVIEW_SCAN_LIMIT)).length;
    const lastBackup = await backupHistory(ctx).first();
    const runnerConfigured = nonEmpty(env.BACKUP_TOKEN);

    const auth = getPublicAuthConfig(
      env,
      server.settings.signupEnabled,
      settings.authProviders ?? undefined,
    );
    // Convex's `process.env` does not enumerate, so name the keys to read.
    const envMap = envLookup(
      env,
      SOCIAL_PROVIDER_DEFINITIONS.flatMap((definition) => [
        definition.clientIdEnv,
        definition.clientSecretEnv,
      ]),
    );
    const availableProviders = SOCIAL_PROVIDER_DEFINITIONS.map((definition) => {
      const configured =
        isEnvValueSet(envMap, definition.clientIdEnv) &&
        isEnvValueSet(envMap, definition.clientSecretEnv);
      const toggle =
        settings.authProviders?.[definition.id as "github" | "google" | "microsoft" | "apple"];
      return {
        id: definition.id,
        displayName: definition.displayName,
        configured,
        // A provider with no credentials is never offered, so it reads as
        // disabled rather than "on but unusable".
        enabled: configured && toggle !== false,
      };
    });
    const email = await overviewEmail(ctx, env);

    return {
      name: server.name,
      version: AULORA_VERSION,
      apiVersion: API_VERSION,
      ownerId: server.ownerId,
      ownerIds: ownerIdsOf(server),
      counts: {
        members: memberCount,
        channels: channelCount,
        devices: deviceCount,
        files: fileCount,
      },
      storage: {
        usedBytes,
        quotaBytes: settings.storageQuotaBytes,
        maxUploadBytes: settings.maxUploadBytes,
      },
      auth: {
        local: auth.local,
        availableProviders,
        providersConfigured: settings.authProviders,
        oidc: overviewOidc(env, applied),
      },
      email: {
        provider: email.provider,
        from: email.from,
        configured: email.configured,
      },
      pushRelay: {
        enabled: settings.pushRelayEnabled,
        url: settings.pushRelayUrl,
        serverId: settings.serverId,
        configured: nonEmpty(env.PUSH_RELAY_URL) && nonEmpty(env.PUSH_RELAY_TOKEN),
      },
      backups: {
        enabled: settings.backupsEnabled,
        runnerConfigured,
        lastRun: lastBackup,
        problem: await backupProblem(ctx, settings, runnerConfigured),
        off: await nightlyOff(ctx, settings),
      },
      license: {
        ...licenseStatus(server.licenseKey),
        maskedKey: maskLicenseKey(server.licenseKey),
      },
      encryption: await encryptionStatus(ctx, env),
    };
  },
});

/** Sets the total storage quota and the largest single upload. */
export const updateStorage = mutation({
  args: { storageQuotaBytes: v.number(), maxUploadBytes: v.number() },
  handler: async (ctx, args) => {
    const { userId } = await requireInstanceAdmin(ctx);
    validateStorageQuotaBytes(args.storageQuotaBytes);
    validateMaxUploadBytes(args.maxUploadBytes, args.storageQuotaBytes);
    const settings = await saveInstanceSettings(ctx, {
      storageQuotaBytes: args.storageQuotaBytes,
      maxUploadBytes: args.maxUploadBytes,
    });
    await writeAudit(ctx, {
      actorId: userId,
      action: "instance.storage.update",
      meta: JSON.stringify({
        storageQuotaBytes: args.storageQuotaBytes,
        maxUploadBytes: args.maxUploadBytes,
      }),
    });
    return settings;
  },
});

/** Enables the relay and sets its URL/server id. Never accepts a token. */
export const updatePushRelay = mutation({
  args: {
    enabled: v.boolean(),
    url: v.optional(v.union(v.string(), v.null())),
    serverId: v.optional(v.union(v.string(), v.null())),
  },
  handler: async (ctx, args) => {
    const { userId } = await requireInstanceAdmin(ctx);
    const url = normalizePushRelayUrl(args.url);
    const serverId =
      args.serverId === undefined || args.serverId === null || args.serverId.trim().length === 0
        ? null
        : args.serverId.trim();
    const settings = await saveInstanceSettings(ctx, {
      pushRelayEnabled: args.enabled,
      pushRelayUrl: url,
      serverId,
    });
    await writeAudit(ctx, {
      actorId: userId,
      action: "instance.pushRelay.update",
      meta: JSON.stringify({ enabled: args.enabled, url, serverId }),
    });
    return settings;
  },
});

/**
 * Turns nightly backups on or off. The runner asks before each one. Turning them
 * off again when they already are confirms a setting from before it did.
 */
export const updateBackups = mutation({
  args: { enabled: v.boolean() },
  handler: async (ctx, args) => {
    const { userId } = await requireInstanceAdmin(ctx);
    const before = await loadInstanceSettings(ctx);
    const changed = before.backupsEnabled !== args.enabled;
    const unconfirmed = !changed && !args.enabled && before.backupsChangedAt === null;
    const settings = await saveInstanceSettings(ctx, {
      backupsEnabled: args.enabled,
      ...(changed ? { backupsChangedAt: Date.now() } : {}),
      ...(unconfirmed ? { backupsChangedAt: (await lastNightOn(ctx)) ?? Date.now() } : {}),
    });
    await writeAudit(ctx, {
      actorId: userId,
      action: "instance.backups.update",
      meta: JSON.stringify({ enabled: args.enabled }),
    });
    return settings;
  },
});

/**
 * Operator-saved auth-provider toggles for the auth request handler. Internal
 * only: the handler needs the same `local` gate the public config advertises,
 * without exposing the raw row. Returns `null` when no row is saved.
 */
export const authProviderToggles = internalQuery({
  args: {},
  returns: v.union(
    v.object({
      github: v.optional(v.boolean()),
      google: v.optional(v.boolean()),
      microsoft: v.optional(v.boolean()),
      apple: v.optional(v.boolean()),
      oidc: v.optional(v.boolean()),
      local: v.optional(v.boolean()),
    }),
    v.null(),
  ),
  handler: async (ctx) => {
    const row = await ctx.db.query("instanceSettings").first();
    return row?.authProviders ?? null;
  },
});

/**
 * Sets per-provider auth toggles. An explicit `false` hides a provider from
 * `server.publicConfig` even when its credentials are configured; absent
 * values inherit the deployment environment. Turning local sign-in off is
 * refused when no other provider is configured and enabled, so the instance is
 * never locked out.
 */
export const updateAuthProviders = mutation({
  args: {
    providers: v.object({
      github: v.optional(v.boolean()),
      google: v.optional(v.boolean()),
      microsoft: v.optional(v.boolean()),
      apple: v.optional(v.boolean()),
      oidc: v.optional(v.boolean()),
      local: v.optional(v.boolean()),
    }),
  },
  handler: async (ctx, args) => {
    const { userId } = await requireInstanceAdmin(ctx);
    if (args.providers.local === false) {
      const { env } = await loadEffectiveEnv(ctx);
      if (!hasOtherSignInProvider(env, args.providers)) {
        throw new ConvexError(
          "Email & password sign-in can’t be turned off while no other sign-in provider is configured and enabled. Set up GitHub, Google, Microsoft, Apple or OIDC first.",
        );
      }
    }
    const settings = await saveInstanceSettings(ctx, { authProviders: args.providers });
    await writeAudit(ctx, {
      actorId: userId,
      action: "instance.authProviders.update",
      meta: JSON.stringify(args.providers),
    });
    return settings;
  },
});
