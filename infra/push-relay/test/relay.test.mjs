import assert from "node:assert/strict";
import { createVerify, generateKeyPairSync } from "node:crypto";
import { once } from "node:events";
import { createServer as createHttp2Server } from "node:http2";
import test from "node:test";
import { loadRelayConfig } from "../src/config.mjs";
import {
  bearerMatches,
  buildApnsJwt,
  createApnsProvider,
  createConcurrencyLimiter,
  createFcmProvider,
  createHttp2Requester,
  createProviderRegistry,
  createUnifiedPushProvider,
  RelayError,
  validateWake,
} from "../src/providers.mjs";
import { createRelayServer } from "../src/server.mjs";

const VALID_WAKE = {
  kind: "message",
  serverId: "srv-1",
  channelId: "chan-1",
  messageId: "msg-1",
  platform: "ios",
  token: "apns-token",
};

const LOOPBACK_HOSTS = ["127.0.0.1", "localhost", "::1"];
const LOCAL_ORIGIN = "http://127.0.0.1";

function isLoopback(url) {
  return LOOPBACK_HOSTS.includes(new URL(url).hostname);
}

async function withServer({ relay, run }) {
  const server = createRelayServer(relay);
  server.listen(0);
  await once(server, "listening");
  const { port } = server.address();
  const base = `${LOCAL_ORIGIN}:${port}`;
  if (!isLoopback(base)) {
    throw new Error(`refusing to contact ${base}`);
  }
  const wakeUrl = `${base}/v1/wake`;
  const nopeUrl = `${base}/nope`;
  function wake(init) {
    return fetch(wakeUrl, init);
  }
  function nope(init) {
    return fetch(nopeUrl, init);
  }
  try {
    await run({ wake, nope });
  } finally {
    server.close();
    await once(server, "close");
  }
}

function fakeProvider() {
  const delivered = [];
  return {
    delivered,
    provider: {
      name: "fake",
      async deliver(wake) {
        delivered.push(wake);
        return { ok: true, status: 202 };
      },
    },
  };
}

test("validateWake accepts only opaque id fields", () => {
  assert.deepEqual(validateWake({ ...VALID_WAKE, v: 1 }), VALID_WAKE);
  assert.throws(() => validateWake({ ...VALID_WAKE, platform: "desktop" }), RelayError);
  assert.throws(() => validateWake({ ...VALID_WAKE, token: "" }), RelayError);
  assert.throws(() => validateWake({ ...VALID_WAKE, body: "message text" }), /unexpected field/);
  assert.throws(() => validateWake(null), RelayError);
});

test("bearerMatches is exact and timing safe", () => {
  assert.equal(bearerMatches("Bearer secret", "secret"), true);
  assert.equal(bearerMatches("Bearer secrets", "secret"), false);
  assert.equal(bearerMatches("Basic secret", "secret"), false);
  assert.equal(bearerMatches(undefined, "secret"), false);
});

test("accepts a valid wake and forwards only opaque ids", async () => {
  const { delivered, provider } = fakeProvider();
  await withServer({
    relay: { token: "secret", providers: { ios: provider } },
    run: async ({ wake }) => {
      const response = await wake({
        method: "POST",
        headers: { authorization: "Bearer secret", "content-type": "application/json" },
        body: JSON.stringify(VALID_WAKE),
      });
      assert.equal(response.status, 202);
      assert.deepEqual(await response.json(), { accepted: true, provider: "fake" });
    },
  });
  assert.equal(delivered.length, 1);
  assert.deepEqual(Object.keys(delivered[0]).sort(), [
    "channelId",
    "kind",
    "messageId",
    "platform",
    "serverId",
    "token",
  ]);
  assert.equal(delivered[0].messageId, "msg-1");
});

test("rejects bad auth, method, path, json, and missing providers", async () => {
  await withServer({
    relay: { token: "secret", providers: { ios: fakeProvider().provider } },
    run: async ({ wake, nope }) => {
      const unauthorized = await wake({ method: "POST", body: "{}" });
      assert.equal(unauthorized.status, 401);

      const notFound = await nope({
        headers: { authorization: "Bearer secret" },
      });
      assert.equal(notFound.status, 404);

      const wrongMethod = await wake({
        headers: { authorization: "Bearer secret" },
      });
      assert.equal(wrongMethod.status, 405);

      const badJson = await wake({
        method: "POST",
        headers: { authorization: "Bearer secret" },
        body: "not json",
      });
      assert.equal(badJson.status, 400);

      const noProvider = await wake({
        method: "POST",
        headers: { authorization: "Bearer secret" },
        body: JSON.stringify({ ...VALID_WAKE, platform: "unifiedpush" }),
      });
      assert.equal(noProvider.status, 503);
    },
  });
});

test("returns 502 when a provider rejects delivery", async () => {
  const provider = {
    name: "fake",
    async deliver() {
      return { ok: false, status: 410 };
    },
  };
  await withServer({
    relay: { token: "t", providers: { ios: provider } },
    run: async ({ wake }) => {
      const response = await wake({
        method: "POST",
        headers: { authorization: "Bearer t" },
        body: JSON.stringify(VALID_WAKE),
      });
      assert.equal(response.status, 502);
      assert.deepEqual(await response.json(), { error: "delivery-failed", status: 410 });
    },
  });
});

test("unifiedpush provider posts content-free ids to the device endpoint", async () => {
  const calls = [];
  const provider = createUnifiedPushProvider({
    resolve: async () => [{ address: "93.184.215.14", family: 4 }],
    send: async ({ url, body }) => {
      calls.push({ url: String(url), body: JSON.parse(body) });
      return 202;
    },
  });
  const result = await provider.deliver({
    ...VALID_WAKE,
    platform: "unifiedpush",
    token: "https://push.example.com/device/abc",
  });
  assert.equal(result.ok, true);
  assert.equal(calls[0].url, "https://push.example.com/device/abc");
  assert.deepEqual(calls[0].body, {
    serverId: "srv-1",
    channelId: "chan-1",
    messageId: "msg-1",
    kind: "message",
  });
  assert.equal(JSON.stringify(calls[0].body).includes("text"), false);
});

test("builds a verifiable ES256 APNs provider token", () => {
  const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const pem = privateKey.export({ type: "pkcs8", format: "pem" }).toString();
  const jwt = buildApnsJwt({
    keyId: "key-id",
    teamId: "team-id",
    key: pem,
    nowSeconds: 1_700_000_000,
  });
  const [header, claims, signature] = jwt.split(".");
  assert.deepEqual(JSON.parse(Buffer.from(header, "base64url").toString()), {
    alg: "ES256",
    kid: "key-id",
  });
  assert.deepEqual(JSON.parse(Buffer.from(claims, "base64url").toString()), {
    iss: "team-id",
    iat: 1_700_000_000,
  });
  const verifier = createVerify("SHA256");
  verifier.update(`${header}.${claims}`);
  verifier.end();
  assert.equal(
    verifier.verify(
      { key: publicKey, dsaEncoding: "ieee-p1363" },
      Buffer.from(signature, "base64url"),
    ),
    true,
  );
});

test("reuses the APNs provider token and refreshes it inside Apple's window", async () => {
  const { privateKey } = generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const pem = privateKey.export({ type: "pkcs8", format: "pem" }).toString();
  // Unique ids so the module-level JWT cache is not shared with other tests.
  const keyId = `key-${process.pid}-${Date.now()}`;
  const teamId = `team-${keyId}`;
  const tokens = [];
  let nowSeconds = 1_700_000_000;
  const provider = createApnsProvider({
    keyId,
    teamId,
    key: pem,
    topic: "dev.spwnd.aulora",
    now: () => nowSeconds,
    request: async ({ headers }) => {
      tokens.push(headers.authorization);
      return { ok: true, status: 200 };
    },
  });

  await provider.deliver(VALID_WAKE);
  await provider.deliver(VALID_WAKE);
  assert.equal(tokens.length, 2);
  assert.equal(tokens[0], tokens[1]);

  // Just past the 45 minute refresh window the token is minted again.
  nowSeconds += 46 * 60;
  await provider.deliver(VALID_WAKE);
  assert.notEqual(tokens[2], tokens[1]);
});

test("reuses one HTTP/2 session per origin and times out a stalled request", async () => {
  const sessions = [];
  const server = createHttp2Server();
  server.on("session", (session) => {
    sessions.push(session);
    session.on("error", () => {});
  });
  server.on("stream", (stream, headers) => {
    if (headers[":path"] === "/slow") {
      return; // never respond: the requester must time out
    }
    stream.respond({ ":status": 200 });
    stream.end("ok");
  });
  server.listen(0);
  await once(server, "listening");
  const { port } = server.address();
  const origin = `http://127.0.0.1:${port}`;
  const request = createHttp2Requester({ defaultTimeoutMs: 200 });
  try {
    const first = await request({ url: `${origin}/a`, headers: {}, body: "x" });
    const second = await request({ url: `${origin}/b`, headers: {}, body: "x" });
    assert.equal(first.ok, true);
    assert.equal(second.ok, true);
    assert.equal(sessions.length, 1);
    await assert.rejects(request({ url: `${origin}/slow`, headers: {}, body: "x" }));
  } finally {
    server.close();
    await once(server, "close");
  }
});

test("bounds deliveries in flight and sheds load past the queue", async () => {
  const limit = createConcurrencyLimiter({ maxConcurrent: 1, maxQueued: 1 });
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  const running = limit(async () => {
    await gate;
    return "first";
  });
  const queued = limit(async () => "second");
  await assert.rejects(
    limit(async () => "third"),
    (error) => error instanceof RelayError,
  );
  release();
  assert.equal(await running, "first");
  assert.equal(await queued, "second");
});

const NON_KEY_FAILURE_TEXT = "invalid service account key";

test("loadRelayConfig enables only fully configured providers", () => {
  assert.throws(() => loadRelayConfig({}), /PUSH_RELAY_TOKEN/);
  const config = loadRelayConfig(
    {
      PUSH_RELAY_TOKEN: "secret",
      PUSH_RELAY_PORT: "9000",
      APNS_KEY_ID: "kid",
      APNS_TEAM_ID: "team",
      APNS_TOPIC: "dev.spwnd.aulora",
      APNS_KEY_PATH: "/keys/apns.p8",
      FCM_PROJECT_ID: "proj",
      FCM_ACCESS_TOKEN: "fcm-token",
      UNIFIEDPUSH_ENABLED: "1",
    },
    { readFile: () => NON_KEY_FAILURE_TEXT },
  );
  assert.equal(config.token, "secret");
  assert.equal(config.port, 9000);
  const registry = createProviderRegistry(config.providers);
  assert.equal(registry.ios.name, "apns");
  assert.equal(registry.android.name, "fcm");
  assert.equal(registry.unifiedpush.name, "unifiedpush");
});

test("only an app of 2.0 gets a push that Android doesn't show by itself", async () => {
  const messages = [];
  const provider = createFcmProvider({
    projectId: "project-1",
    accessToken: "token",
    fetchImpl: async (_url, init) => {
      messages.push(JSON.parse(init.body).message);
      return new Response("{}", { status: 200 });
    },
  });
  for (const [v, kind] of [
    [1, "message"],
    [2, "message"],
    [2, "call"],
  ]) {
    await provider.deliver(validateWake({ ...VALID_WAKE, platform: "android", v, kind }));
  }
  const [old, message, call] = messages;
  assert.equal(old.notification.body, "New message");
  assert.equal(message.notification, undefined);
  assert.deepEqual(message.android, { priority: "high" });
  assert.equal(message.data.messageId, VALID_WAKE.messageId);
  assert.deepEqual(call.android, { priority: "high", ttl: "60s" });
});
test("FCM exchanges a service account assertion and reuses the short-lived token", async () => {
  const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  const requests = [];
  const provider = createFcmProvider({
    projectId: "project-1",
    serviceAccount: {
      client_email: "sender@example.iam.gserviceaccount.com",
      private_key: privateKey.export({ type: "pkcs8", format: "pem" }),
    },
    fetchImpl: async (url, init) => {
      requests.push({ url, init });
      return url.includes("oauth2.googleapis.com")
        ? new Response(JSON.stringify({ access_token: "fresh-token", expires_in: 3600 }), {
            status: 200,
          })
        : new Response("{}", { status: 200 });
    },
  });
  await provider.deliver({ ...VALID_WAKE, platform: "android" });
  await provider.deliver({ ...VALID_WAKE, platform: "android" });
  assert.equal(requests.filter(({ url }) => url.includes("oauth2.googleapis.com")).length, 1);
  assert.equal(requests[1].init.headers.authorization, "Bearer fresh-token");
  // Every outbound FCM request is bounded by a timeout signal.
  assert.ok(requests[0].init.signal instanceof AbortSignal);
  assert.ok(requests[1].init.signal instanceof AbortSignal);
});

test("sheds load with 503 when the relay is at capacity", async () => {
  let started;
  const startedPromise = new Promise((resolve) => {
    started = resolve;
  });
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  const provider = {
    name: "fake",
    async deliver() {
      started();
      await gate;
      return { ok: true, status: 202 };
    },
  };
  await withServer({
    relay: { token: "t", providers: { ios: provider }, maxConcurrent: 1, maxQueued: 0 },
    run: async ({ wake }) => {
      const init = {
        method: "POST",
        headers: { authorization: "Bearer t" },
        body: JSON.stringify(VALID_WAKE),
      };
      const first = wake(init);
      await startedPromise;
      const second = await wake(init);
      assert.equal(second.status, 503);
      assert.deepEqual(await second.json(), {
        error: "relay-busy",
        message: "relay is at capacity",
      });
      release();
      assert.equal((await first).status, 202);
    },
  });
});
