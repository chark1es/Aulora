/**
 * Aulora push-relay provider adapters.
 *
 * The relay only ever forwards **content-free wakeups**: an opaque server id,
 * channel id and message id (plus the platform/scheme). It never carries
 * message text, sender names or any other payload. Aulora encrypts content
 * server-side, so the relay cannot read anything it carries; the app fetches
 * and decrypts authorized content from its own server.
 *
 * Each provider takes the validated wake and builds its own provider-specific
 * envelope. Providers are injectable so the contract is unit-tested without
 * real APNs/FCM credentials.
 */

import { createSign, timingSafeEqual } from "node:crypto";
import { checkEndpoint, EndpointRefused, postOnce } from "./endpoint.mjs";

export const MOBILE_PLATFORMS = ["ios", "android", "unifiedpush"];

/** Wake fields, already validated to contain only opaque identifiers. */
export const WAKE_FIELDS = ["serverId", "channelId", "messageId", "platform", "token", "kind"];
const MAX_ID_LENGTH = 512;

const SHOWN_KINDS = ["message", "call"];
/**
 * Something that the phone shows is over: it was read elsewhere, or a call stopped ringing.
 * Nobody may see or hear these. Only a 2.0 server sends them, and only its apps know them.
 */
const SILENT_KINDS = ["seen", "ended"];

export class RelayError extends Error {
  /**
   * @param {string} code machine-readable error code
   * @param {string} message human-readable message (no secrets)
   * @param {number} status HTTP status to return
   */
  constructor(code, message, status) {
    super(message);
    this.name = "RelayError";
    this.code = code;
    this.status = status;
  }
}

/** The ids passed downstream to a provider; deliberately no message text. */
export function contentFreePayload(wake) {
  return {
    serverId: wake.serverId,
    channelId: wake.channelId,
    messageId: wake.messageId,
    kind: wake.kind,
  };
}

function requireId(value, field) {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_ID_LENGTH) {
    throw new RelayError("bad-request", `${field} must be a non-empty string`, 400);
  }
  return value;
}

/**
 * Validates a wake request body. Rejects unknown/extra fields so a caller can
 * never smuggle a payload through the relay.
 */
export function validateWake(body) {
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    throw new RelayError("bad-request", "body must be a JSON object", 400);
  }
  for (const field of Object.keys(body)) {
    if (field !== "v" && !WAKE_FIELDS.includes(field)) {
      throw new RelayError("bad-request", `unexpected field: ${field}`, 400);
    }
  }
  const platform = body.platform;
  if (typeof platform !== "string" || !MOBILE_PLATFORMS.includes(platform)) {
    throw new RelayError("bad-request", "unsupported platform", 400);
  }
  const kind = body.kind ?? "message";
  const known = body.v === 2 ? [...SHOWN_KINDS, ...SILENT_KINDS] : SHOWN_KINDS;
  // The Aulora server takes this answer to an unknown kind as "an older relay".
  if (!known.includes(kind)) {
    throw new RelayError("bad-request", "unsupported notification kind", 400);
  }
  const token = requireId(body.token, "token");
  if (platform !== "unifiedpush" && token.length > MAX_ID_LENGTH) {
    throw new RelayError("bad-request", "token is too long", 400);
  }
  return {
    serverId: requireId(body.serverId, "serverId"),
    channelId: requireId(body.channelId, "channelId"),
    messageId: requireId(body.messageId, "messageId"),
    platform,
    token,
    kind,
    // The apps of 2.0 ask their server what a wake is about, and show that themselves.
    ...(body.v === 2 ? { appShows: true } : {}),
  };
}

/** Timing-safe bearer-token check. */
export function bearerMatches(header, expected) {
  if (typeof header !== "string" || !header.startsWith("Bearer ")) {
    return false;
  }
  const provided = Buffer.from(header.slice("Bearer ".length));
  const secret = Buffer.from(expected);
  if (provided.length !== secret.length) {
    return false;
  }
  return timingSafeEqual(provided, secret);
}

function base64Url(buffer) {
  return Buffer.from(buffer)
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/**
 * Builds an APNs provider (token-based) JWT. ES256 over header.payload; the
 * signature is converted from DER to the JOSE raw r‖s form.
 */
export function buildApnsJwt({ keyId, teamId, key, nowSeconds = Math.floor(Date.now() / 1000) }) {
  const header = base64Url(JSON.stringify({ alg: "ES256", kid: keyId }));
  const claims = base64Url(JSON.stringify({ iss: teamId, iat: nowSeconds }));
  const signingInput = `${header}.${claims}`;
  const signer = createSign("SHA256");
  signer.update(signingInput);
  signer.end();
  const der = signer.sign({ key, dsaEncoding: "der" });
  return `${signingInput}.${base64Url(derToJose(der))}`;
}

/** Converts an ECDSA DER signature to the fixed 64-byte JOSE encoding. */
export function derToJose(der) {
  let offset = 0;
  const nextByte = () => {
    const byte = der.at(offset);
    if (byte === undefined) {
      throw new RelayError("provider-error", "malformed ECDSA signature", 500);
    }
    return byte;
  };
  if (nextByte() !== 0x30) {
    throw new RelayError("provider-error", "malformed ECDSA signature", 500);
  }
  offset += 1;
  if (nextByte() === 0x81) {
    offset += 2;
  } else {
    offset += 1;
  }
  const readInt = () => {
    if (nextByte() !== 0x02) {
      throw new RelayError("provider-error", "malformed ECDSA signature", 500);
    }
    offset += 1;
    const length = nextByte();
    offset += 1;
    let value = der.subarray(offset, offset + length);
    offset += length;
    while (value.length > 32 && value.at(0) === 0) {
      value = value.subarray(1);
    }
    const padded = Buffer.alloc(32);
    value.copy(padded, 32 - value.length);
    return padded;
  };
  const r = readInt();
  const s = readInt();
  return Buffer.concat([r, s]);
}

const APNS_HOSTS = new Map([
  ["production", "https://api.push.apple.com"],
  ["sandbox", "https://api.sandbox.push.apple.com"],
]);

/** Upper bound for a single outbound provider request. */
export const REQUEST_TIMEOUT_MS = 10_000;

/**
 * Apple rejects an APNs provider JWT older than one hour and requires a fresh
 * one at least every 60 minutes; refresh well inside that window and reuse the
 * token across notifications. Cached per `teamId:keyId`.
 */
export const APNS_JWT_TTL_SECONDS = 45 * 60;
const apnsJwtCache = new Map();

function apnsJwtFor({ keyId, teamId, key, nowSeconds }) {
  const cacheKey = `${teamId}:${keyId}`;
  const cached = apnsJwtCache.get(cacheKey);
  if (cached !== undefined && nowSeconds - cached.issuedAt < APNS_JWT_TTL_SECONDS) {
    return cached.jwt;
  }
  const jwt = buildApnsJwt({ keyId, teamId, key, nowSeconds });
  apnsJwtCache.set(cacheKey, { jwt, issuedAt: nowSeconds });
  return jwt;
}

let http2Promise = null;
function loadHttp2() {
  http2Promise ??= import("node:http2");
  return http2Promise;
}

/**
 * A reusable HTTP/2 requester: one session per origin, reconnected on an error
 * or a GOAWAY, so a burst of wakeups does not open a fresh TLS connection per
 * notification. Every request is bounded by `signal` (the APNs provider passes
 * `AbortSignal.timeout`) or the default timeout, and a timed-out connection is
 * dropped so the next request reconnects.
 */
const defaultApnsRequest = createHttp2Requester();

/** What Apple is told to do with a wake, beside whom it is for. */
function appleEnvelope(wake) {
  if (SILENT_KINDS.includes(wake.kind)) {
    // Apple refuses a higher priority for these, and may drop them.
    return {
      headers: { "apns-push-type": "background", "apns-priority": "5" },
      aps: { "content-available": 1 },
    };
  }
  return {
    headers: { "apns-push-type": "alert", "apns-priority": "10" },
    aps: {
      alert: wake.kind === "call" ? "Incoming Aulora call" : "New Aulora message",
      sound: wake.kind === "call" ? "default" : undefined,
      "mutable-content": 1,
    },
  };
}

/**
 * APNs adapter. `request` is injectable (defaults to the shared HTTP/2
 * requester) so the provider can be exercised without contacting Apple.
 */
export function createApnsProvider({
  keyId,
  teamId,
  key,
  topic,
  environment = "production",
  request = defaultApnsRequest,
  now = () => Math.floor(Date.now() / 1000),
} = {}) {
  for (const [field, value] of Object.entries({ keyId, teamId, key, topic })) {
    if (typeof value !== "string" || value.length === 0) {
      throw new RelayError("config-error", `APNs ${field} is required`, 500);
    }
  }
  const host = APNS_HOSTS.get(environment) ?? APNS_HOSTS.get("production");
  return {
    name: "apns",
    async deliver(wake) {
      const jwt = apnsJwtFor({ keyId, teamId, key, nowSeconds: now() });
      const { headers, aps } = appleEnvelope(wake);
      const body = JSON.stringify({ aps, aulora: contentFreePayload(wake) });
      return await request({
        url: `${host}/3/device/${wake.token}`,
        headers: {
          authorization: `bearer ${jwt}`,
          "apns-topic": topic,
          ...headers,
          "content-type": "application/json",
        },
        body,
        signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
      });
    },
  };
}

/** Android shows this text by itself while the app is closed. Apps of 1.x need it. */
function shownByAndroid(wake) {
  const isCall = wake.kind === "call";
  return {
    notification: { title: "Aulora", body: isCall ? "Incoming call" : "New message" },
    android: {
      priority: isCall ? "high" : "normal",
      notification: { channel_id: isCall ? "calls" : "default" },
    },
  };
}

/**
 * Wakes the app and shows nothing. Only a high priority does that while the phone sleeps, and
 * what was read elsewhere can wait until it is awake. A call is over after a minute.
 */
function dataOnly(wake) {
  const priority = wake.kind === "seen" ? "normal" : "high";
  const rings = wake.kind === "call" || wake.kind === "ended";
  return { android: { priority, ...(rings ? { ttl: "60s" } : {}) } };
}

/** FCM HTTP v1 adapter. The OAuth access token is supplied by the operator. */
export function createFcmProvider({
  projectId,
  accessToken,
  serviceAccount,
  fetchImpl = fetch,
  now = () => Date.now(),
} = {}) {
  if (typeof projectId !== "string" || projectId.length === 0) {
    throw new RelayError("config-error", "FCM projectId is required", 500);
  }
  if (
    !accessToken &&
    (typeof serviceAccount?.client_email !== "string" ||
      typeof serviceAccount?.private_key !== "string")
  ) {
    throw new RelayError("config-error", "FCM access token or service account is required", 500);
  }
  let cachedToken;
  let tokenExpiresAt = 0;
  async function bearerToken() {
    if (cachedToken && now() < tokenExpiresAt - 60_000) return cachedToken;
    if (accessToken) return accessToken;
    const issuedAt = Math.floor(now() / 1000);
    const jwtHeader = base64Url(JSON.stringify({ alg: "RS256", typ: "JWT" }));
    const jwtClaims = base64Url(
      JSON.stringify({
        iss: serviceAccount.client_email,
        scope: "https://www.googleapis.com/auth/firebase.messaging",
        aud: "https://oauth2.googleapis.com/token",
        iat: issuedAt,
        exp: issuedAt + 3600,
      }),
    );
    const input = `${jwtHeader}.${jwtClaims}`;
    const signer = createSign("RSA-SHA256");
    signer.update(input);
    signer.end();
    const assertion = `${input}.${base64Url(signer.sign(serviceAccount.private_key))}`;
    const response = await fetchImpl("https://oauth2.googleapis.com/token", {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion,
      }),
      signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    });
    if (!response.ok) throw new RelayError("provider-error", "FCM token request failed", 502);
    const data = await response.json();
    if (typeof data.access_token !== "string" || typeof data.expires_in !== "number") {
      throw new RelayError("provider-error", "FCM token response is invalid", 502);
    }
    cachedToken = data.access_token;
    tokenExpiresAt = now() + data.expires_in * 1000;
    return cachedToken;
  }
  return {
    name: "fcm",
    async deliver(wake) {
      const token = await bearerToken();
      const response = await fetchImpl(
        `https://fcm.googleapis.com/v1/projects/${projectId}/messages:send`,
        {
          method: "POST",
          headers: {
            authorization: `Bearer ${token}`,
            "content-type": "application/json",
          },
          signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
          body: JSON.stringify({
            message: {
              token: wake.token,
              data: contentFreePayload(wake),
              ...(wake.appShows ? dataOnly(wake) : shownByAndroid(wake)),
            },
          }),
        },
      );
      return { ok: response.ok, status: response.status };
    },
  };
}

function rejectWhenAborted(signal) {
  return new Promise((_resolve, reject) => {
    signal.addEventListener("abort", () => reject(signal.reason), { once: true });
  });
}

/**
 * UnifiedPush adapter: the "token" is the device's own push endpoint URL. Fully
 * self-hosted, no Google or Apple in the path. `endpoint.mjs` decides where a
 * wake may go; `allowedHosts` may use plain HTTP and private addresses.
 */
export function createUnifiedPushProvider({
  allowedHosts,
  resolve,
  send = postOnce,
  timeoutMs = REQUEST_TIMEOUT_MS,
} = {}) {
  return {
    name: "unifiedpush",
    async deliver(wake) {
      // One limit for the lookup, the connection and the answer.
      const signal = AbortSignal.timeout(timeoutMs);
      try {
        const { url, addresses } = await Promise.race([
          checkEndpoint(wake.token, { allowedHosts, resolve }),
          rejectWhenAborted(signal),
        ]);
        const status = await send({
          url,
          addresses,
          headers: { "content-type": "application/json" },
          body: JSON.stringify(contentFreePayload(wake)),
          signal,
        });
        return { ok: status >= 200 && status < 300, status };
      } catch (error) {
        if (error instanceof EndpointRefused) {
          // 410, because the Aulora server repeats a wake after any other error.
          throw new RelayError("endpoint-refused", "endpoint not accepted", 410);
        }
        return { ok: false, status: 0 };
      }
    },
  };
}

/**
 * Bounds provider deliveries in flight so a burst of wakeups cannot open an
 * unbounded number of outbound requests or grow memory without limit. Requests
 * above the in-flight cap queue up to `maxQueued`; beyond that the relay sheds
 * load with a retryable 503.
 */
export function createConcurrencyLimiter({ maxConcurrent = 64, maxQueued = 512 } = {}) {
  let active = 0;
  const queue = [];
  return async function limit(fn) {
    if (active >= maxConcurrent) {
      if (queue.length >= maxQueued) {
        throw new RelayError("relay-busy", "relay is at capacity", 503);
      }
      await new Promise((resolve) => queue.push(resolve));
    }
    active += 1;
    try {
      return await fn();
    } finally {
      active -= 1;
      const next = queue.shift();
      if (next !== undefined) {
        next();
      }
    }
  };
}

/** Builds the platform→provider registry from configuration. */
export function createProviderRegistry(config = {}) {
  const providers = {};
  if (config.apns) {
    providers.ios = createApnsProvider(config.apns);
  }
  if (config.fcm) {
    providers.android = createFcmProvider(config.fcm);
  }
  if (config.unifiedpush !== undefined) {
    providers.unifiedpush = createUnifiedPushProvider(config.unifiedpush);
  }
  return providers;
}

export function createHttp2Requester({ defaultTimeoutMs = REQUEST_TIMEOUT_MS } = {}) {
  const sessions = new Map();

  function sessionFor(module, origin) {
    const existing = sessions.get(origin);
    if (existing !== undefined) {
      return existing;
    }
    const client = module.connect(origin);
    const entry = { client };
    const drop = () => {
      if (sessions.get(origin) === entry) {
        sessions.delete(origin);
      }
    };
    client.on("error", drop);
    client.on("goaway", () => {
      drop();
      client.close();
    });
    client.on("close", drop);
    sessions.set(origin, entry);
    return entry;
  }

  function forget(origin, entry) {
    if (sessions.get(origin) === entry) {
      sessions.delete(origin);
    }
  }

  return async function request({ url, headers, body, signal, timeoutMs }) {
    const module = await loadHttp2();
    const target = new URL(url);
    const entry = sessionFor(module, target.origin);
    const effectiveSignal = signal ?? AbortSignal.timeout(timeoutMs ?? defaultTimeoutMs);
    return await new Promise((resolve, reject) => {
      let settled = false;
      const onAbort = () => {
        // A dead or slow connection may be unusable; drop it so the next
        // request reconnects.
        forget(target.origin, entry);
        entry.client.destroy();
        finish(
          reject,
          effectiveSignal.reason instanceof Error
            ? effectiveSignal.reason
            : new RelayError("provider-error", "APNs request timed out", 504),
        );
      };
      const finish = (settle, value) => {
        if (settled) {
          return;
        }
        settled = true;
        effectiveSignal.removeEventListener("abort", onAbort);
        settle(value);
      };
      if (effectiveSignal.aborted) {
        onAbort();
        return;
      }
      effectiveSignal.addEventListener("abort", onAbort, { once: true });
      let status = 0;
      const stream = entry.client.request({
        ":method": "POST",
        ":path": target.pathname,
        ...headers,
      });
      stream.on("response", (responseHeaders) => {
        status = Number(responseHeaders[":status"] ?? 0);
      });
      stream.on("error", (error) => {
        finish(reject, error);
      });
      stream.on("close", () => {
        finish(resolve, { ok: status >= 200 && status < 300, status });
      });
      // Drain the response body so the stream reaches `close` and the shared
      // session is not left with an unconsumed, back-pressured stream.
      stream.resume();
      stream.end(body);
    });
  };
}
