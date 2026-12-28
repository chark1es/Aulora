import { WELL_KNOWN_PATH, type WellKnown } from "@aulora/core";
import { httpRouter } from "convex/server";
import { api } from "./_generated/api";
import { authComponent, createAuth } from "./auth";
import { registerBotRoutes } from "./botHttp";
import { registerBotMcpRoutes } from "./botMcpHttp";
import { httpAction, httpActionWhileFrozen } from "./lib/functions";
import { registerNativeAuthRoutes } from "./nativeAuth";
import { registerTranscriptionRoutes } from "./transcriptionHttp";
import { registerWebhookRoutes } from "./webhookHttp";

const http = httpRouter();

// Mounts the full Better Auth HTTP surface (sign-in/up, callbacks, OAuth, ...).
// `set-auth-token` carries the bearer session token to cross-origin clients.
authComponent.registerRoutes(http, createAuth, {
  cors: { allowedHeaders: [], exposedHeaders: ["set-auth-token"] },
});

// First-party OAuth start/finish/exchange for native and desktop clients.
registerNativeAuthRoutes(http);

// Bot token exchange and the bot-runner API (see `botHttp.ts`).
registerBotRoutes(http);

// Bot-management MCP server (see `botMcpHttp.ts`).
registerBotMcpRoutes(http);

// Incoming webhooks (see `webhookHttp.ts`).
registerWebhookRoutes(http);

// Transcriber segment/model ingest (see `transcriptionHttp.ts`).
registerTranscriptionRoutes(http);

// Discovery uses current workspace settings and does not depend on setup's
// static document. Keep the response limited to the client discovery contract.
http.route({
  path: WELL_KNOWN_PATH,
  method: "GET",
  handler: httpActionWhileFrozen(async (ctx, request) => {
    const config = await ctx.runQuery(api.server.publicConfig, {});
    // The web gateway proxies both discovery and the client API. Clients that
    // reached it can use that same origin instead of a separate API hostname.
    const convexUrl =
      request.headers.get("X-Aulora-Api-Proxy") === "same-origin"
        ? config.siteUrl
        : config.convexUrl;
    const document: WellKnown = {
      name: config.name,
      version: config.version,
      apiVersion: config.apiVersion,
      convexUrl,
      siteUrl: config.siteUrl,
      iconSeed: config.iconSeed,
      // The discovery contract is consumed by older strict parsers. Do not add
      // fields here: `minPasswordLength` is newer and is exposed only through
      // the live `server.publicConfig` query, which old clients do not validate.
      auth: {
        local: {
          enabled: config.auth.local.enabled,
          signup: config.auth.local.signup,
        },
        providers: config.auth.providers,
      },
      encryption: config.encryption,
    };
    return new Response(JSON.stringify(document), {
      headers: {
        "Content-Type": "application/json",
        "Access-Control-Allow-Origin": "*",
        "Cache-Control": "no-store",
      },
    });
  }),
});

/**
 * Serves decrypted file bytes for a signed short-lived token. Files are sealed
 * at rest (`file.bytes`), so the plain Convex storage URL is useless to a
 * client; this route is the `files.get` `url`. The token itself authorizes the
 * request, so no session is required (which lets `<img>`/`<video>` fetch bytes
 * directly). The alternative programmatic path is `files.download`.
 */
http.route({
  path: "/files/download",
  method: "GET",
  handler: httpActionWhileFrozen(async (ctx, request) => {
    const params = new URL(request.url).searchParams;
    const token = params.get("token");
    if (token === null || token.length === 0) {
      return new Response("Missing token", { status: 400 });
    }
    // `variant` selects the small thumbnail when one exists; anything else
    // (including a missing thumbnail) serves the original bytes.
    const variant = params.get("variant") === "thumbnail" ? ("thumbnail" as const) : undefined;
    try {
      const { bytes } = await ctx.runAction(api.files.download, {
        token,
        ...(variant !== undefined ? { variant } : {}),
      });
      return new Response(bytes, {
        status: 200,
        headers: {
          "content-type": "application/octet-stream",
          "content-length": String(bytes.byteLength),
          "cache-control": "private, no-store",
        },
      });
    } catch {
      return new Response("Invalid or expired token", { status: 403 });
    }
  }),
});

function json(body: unknown, status: number): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function readString(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

/**
 * First-run setup endpoint for the setup CLI container. The token may be sent
 * as `setupToken` in the JSON body or as the `x-setup-token` header. It is
 * never echoed back or logged.
 */
http.route({
  path: "/setup/initialize",
  method: "POST",
  handler: httpAction(async (ctx, request) => {
    let body: unknown;
    try {
      body = await request.json();
    } catch {
      return json({ ok: false, error: "INVALID_JSON" }, 400);
    }
    if (typeof body !== "object" || body === null || Array.isArray(body)) {
      return json({ ok: false, error: "INVALID_BODY" }, 400);
    }
    const record = body as Record<string, unknown>;

    const token = readString(record.setupToken) ?? request.headers.get("x-setup-token");
    const name = readString(record.name);
    const email = readString(record.email);
    const password = readString(record.password);
    if (token === null || name === null || email === null || password === null) {
      return json({ ok: false, error: "MISSING_FIELDS" }, 400);
    }

    const displayName = readString(record.displayName);
    try {
      const result = await ctx.runAction(api.setup.initialize, {
        token,
        name,
        email,
        password,
        ...(displayName !== null ? { displayName } : {}),
      });
      return json({ ok: true, ...result }, 200);
    } catch {
      return json({ ok: false, error: "SETUP_FAILED" }, 400);
    }
  }),
});

export default http;
