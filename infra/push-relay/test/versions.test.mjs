/**
 * A server and its relay are updated at different times. Whichever comes first, people keep
 * getting notifications.
 *
 * | Server | Relay | On Android |
 * | --- | --- | --- |
 * | 1.x | 1.9.1 | Android shows a text by itself |
 * | 1.x | new | The same, byte for byte. An app of 1.x shows nothing for data alone |
 * | 2.0 | 1.9.1 | The same text |
 * | 2.0 | new | Only data. The app asks its server and shows what it finds |
 *
 * Only the last pair can also tell a phone that a notice is over. With an older relay the
 * server gets a 400 and leaves it be.
 */
import assert from "node:assert/strict";
import { generateKeyPairSync } from "node:crypto";
import { test } from "node:test";
import * as now from "../src/providers.mjs";
import * as before from "./fixtures/providers-1.9.1.mjs";

/** What `packages/convex/convex/lib/pushRelay.ts` sends. */
const OLD_SERVER = {
  v: 1,
  serverId: "srv-1",
  channelId: "chan-1",
  messageId: "msg-1",
  token: "device-token",
};
/** What `rust/backend/src/notifications/push.rs` sends. Its own test has the same fields. */
const NEW_SERVER = { ...OLD_SERVER, v: 2, channelId: "-", messageId: "wake-1" };

const KINDS = ["message", "call"];

/** Made up for this run. */
const KEY = generateKeyPairSync("ec", { namedCurve: "prime256v1" }).privateKey.export({
  type: "pkcs8",
  format: "pem",
});

/** The message that Google gets. */
async function google(relay, body) {
  let sent;
  const provider = relay.createFcmProvider({
    projectId: "project-1",
    accessToken: "token",
    fetchImpl: async (_url, init) => {
      sent = JSON.parse(init.body).message;
      return new Response("{}", { status: 200 });
    },
  });
  await provider.deliver(relay.validateWake({ ...body, platform: "android" }));
  return sent;
}

/** What Apple gets, without the signature, which is another one each time. */
async function apple(relay, body) {
  let sent;
  const provider = relay.createApnsProvider({
    keyId: "KEY",
    teamId: "TEAM",
    topic: "dev.spwnd.aulora",
    key: KEY,
    request: async ({ url, headers, body: text }) => {
      const { authorization: _, ...rest } = headers;
      sent = { url, headers: rest, body: JSON.parse(text) };
      return { ok: true, status: 200 };
    },
  });
  await provider.deliver(relay.validateWake({ ...body, platform: "ios" }));
  return sent;
}

for (const kind of KINDS) {
  const old = { ...OLD_SERVER, kind };
  const next = { ...NEW_SERVER, kind };
  const text = kind === "call" ? "Incoming call" : "New message";

  test(`1.x server, 1.9.1 relay, ${kind}: Android shows a text`, async () => {
    assert.equal((await google(before, old)).notification.body, text);
  });

  test(`1.x server, new relay, ${kind}: nothing changes`, async () => {
    assert.deepEqual(await google(now, old), await google(before, old));
    assert.deepEqual(await apple(now, old), await apple(before, old));
    // The first servers of 1.x didn't say a version.
    const { v: _, ...unnamed } = old;
    assert.deepEqual(await google(now, unnamed), await google(before, unnamed));
  });

  test(`2.0 server, 1.9.1 relay, ${kind}: the text leads somewhere`, async () => {
    const message = await google(before, next);
    assert.equal(message.notification.body, text);
    assert.equal(message.data.messageId, "wake-1");
    assert.equal(message.data.serverId, "srv-1");
  });

  test(`2.0 server, new relay, ${kind}: the app decides`, async () => {
    const message = await google(now, next);
    assert.equal(message.notification, undefined);
    assert.equal(message.android.notification, undefined);
    assert.equal(message.android.priority, "high");
    assert.deepEqual(message.data, (await google(before, next)).data);
    // On an iPhone the app's extension replaces the text, with either relay.
    const alert = await apple(now, next);
    assert.deepEqual(alert, await apple(before, next));
    assert.equal(alert.body.aps["mutable-content"], 1);
  });
}

for (const kind of ["seen", "ended"]) {
  const over = { ...NEW_SERVER, kind };

  test(`${kind}: nobody sees or hears it`, async () => {
    const message = await google(now, over);
    assert.equal(message.notification, undefined);
    assert.equal(message.android.notification, undefined);
    assert.equal(message.android.priority, kind === "ended" ? "high" : "normal");
    assert.equal(message.data.kind, kind);
    const sent = await apple(now, over);
    assert.deepEqual(sent.body.aps, { "content-available": 1 });
    assert.equal(sent.body.aulora.kind, kind);
    assert.equal(sent.headers["apns-push-type"], "background");
    assert.equal(sent.headers["apns-priority"], "5");
  });

  test(`${kind}: refused where no app would know it`, () => {
    const refused = { code: "bad-request", status: 400 };
    const android = { ...over, platform: "android" };
    assert.throws(() => before.validateWake(android), refused);
    assert.throws(() => now.validateWake({ ...android, v: 1 }), refused);
  });
}
