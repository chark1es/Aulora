/**
 * Where the relay may send a UnifiedPush wake. Names come from a fake resolver.
 * Requests that really leave go to a server of this test on the loopback address.
 */
import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { loadRelayConfig } from "../src/config.mjs";
import { addressKind, checkEndpoint, EndpointRefused, parseAllowedHosts } from "../src/endpoint.mjs";
import { createUnifiedPushProvider, RelayError } from "../src/providers.mjs";
import { createRelayServer } from "../src/server.mjs";

const PUBLIC = "93.184.215.14";
const wakeFor = (token) => ({
  kind: "message",
  serverId: "srv-1",
  channelId: "chan-1",
  messageId: "msg-1",
  platform: "unifiedpush",
  token,
});
const answers = (...addresses) =>
  addresses.map((address) => ({ address, family: address.includes(":") ? 6 : 4 }));
const allowed = (text) => parseAllowedHosts(text).hosts;

async function withPushServer(handler, run) {
  const requests = [];
  const server = createServer((request, response) => {
    requests.push({ url: request.url, host: request.headers.host });
    handler(request, response);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address();
  try {
    await run({ port, requests });
  } finally {
    server.closeAllConnections();
    server.close();
  }
}

test("classifies special addresses, in every notation", () => {
  const cases = new Map([
    ["public", [PUBLIC, "8.8.8.8", "2606:4700::1111", `::ffff:${PUBLIC}`, "64:ff9b::808:808"]],
    [
      "local",
      ["10.1.2.3", "100.64.0.1", "127.0.0.1", "172.31.255.255", "192.168.1.1", "::1", "fd00::1"]
        // The same address inside IPv6.
        .concat(["::ffff:127.0.0.1", "::ffff:7f00:1", "0:0:0:0:0:ffff:c0a8:0101"])
        .concat(["64:ff9b::10.0.0.1"]),
    ],
    [
      "refused",
      ["0.0.0.0", "169.254.169.254", "192.0.2.1", "198.18.0.1", "224.0.0.1", "255.255.255.255"]
        .concat(["::", "fe80::1", "fe80::1%eth0", "ff02::1", "2001:db8::1", "2002:7f00:1::"])
        .concat(["2001::1", "::ffff:169.254.169.254", "::7f00:1", "64:ff9b:1::1", "", "nonsense"]),
    ],
  ]);
  for (const [kind, addresses] of cases) {
    for (const address of addresses) assert.equal(addressKind(address), kind, address);
  }
});

test("refuses everything that is not https to a public address", async () => {
  const names = new Map([
    ["push.example.com", answers(PUBLIC)],
    ["postgres", answers("172.20.0.2")],
    ["inside.example.com", answers("10.0.0.5")],
    ["inside6.example.com", answers("::ffff:10.0.0.5")],
    // One private address among public ones is enough.
    ["mixed.example.com", answers(PUBLIC, "192.168.1.1")],
    ["empty.example.com", []],
  ]);
  const resolve = async (name) => {
    if (!names.has(name)) throw new Error("ENOTFOUND");
    return names.get(name);
  };
  const { addresses } = await checkEndpoint("https://push.example.com/x", { resolve });
  assert.deepEqual(addresses, answers(PUBLIC));
  for (const token of [
    "http://push.example.com/x",
    "https://postgres:5432/",
    "https://inside.example.com/",
    "https://inside6.example.com/",
    "https://mixed.example.com/",
    "https://empty.example.com/",
    "https://unknown.example.com/",
    "https://user:password@push.example.com/",
    "https://127.0.0.1/",
    "https://2130706433/",
    "https://0x7f.1/",
    "https://[::1]/",
    "https://[::ffff:127.0.0.1]/",
    "https://169.254.169.254/latest/meta-data/",
    "ftp://push.example.com/x",
    "file:///etc/passwd",
    "not a url",
  ]) {
    await assert.rejects(checkEndpoint(token, { resolve }), EndpointRefused, token);
  }
});

test("connects to the address it checked when the name answers differently later", async () => {
  let lookups = 0;
  const resolve = async () => {
    lookups++;
    return answers(lookups === 1 ? PUBLIC : "127.0.0.1");
  };
  const used = [];
  const provider = createUnifiedPushProvider({
    resolve,
    send: async ({ url, addresses }) => {
      used.push([url.hostname, addresses]);
      return 200;
    },
  });
  assert.deepEqual(await provider.deliver(wakeFor("https://rebind.example.com/x")), {
    ok: true,
    status: 200,
  });
  assert.equal(lookups, 1);
  assert.deepEqual(used, [["rebind.example.com", answers(PUBLIC)]]);
  // The next wake is checked again, and refused.
  await assert.rejects(provider.deliver(wakeFor("https://rebind.example.com/x")), RelayError);
});

test("the real connection uses the checked address and keeps the name", async () => {
  await withPushServer(
    (_request, response) => response.writeHead(202).end(),
    async ({ port, requests }) => {
      let lookups = 0;
      // The name exists nowhere, so any lookup but this one would fail.
      const provider = createUnifiedPushProvider({
        allowedHosts: allowed(`ntfy.home.test:${port}`),
        resolve: async () => {
          lookups++;
          return answers(lookups === 1 ? "127.0.0.1" : "10.255.255.1");
        },
      });
      const result = await provider.deliver(wakeFor(`http://ntfy.home.test:${port}/up?x=1`));
      assert.deepEqual(result, { ok: true, status: 202 });
      assert.deepEqual(requests, [{ url: "/up?x=1", host: `ntfy.home.test:${port}` }]);
      assert.equal(lookups, 1);
    },
  );
});

test("a listed host may use http and private addresses, but only on its port", async () => {
  const resolve = async () => answers("192.168.1.20");
  const allowedHosts = allowed("ntfy.home, 10.0.0.9:8080 [fd00::9]:8080,NAS.home:8443");
  for (const token of [
    "http://ntfy.home/x",
    "https://ntfy.home/x",
    "http://10.0.0.9:8080/x",
    "http://[fd00::9]:8080/x",
    "https://nas.home:8443/x",
  ]) {
    await checkEndpoint(token, { allowedHosts, resolve });
  }
  for (const token of [
    "http://ntfy.home:9000/x",
    "http://10.0.0.9/x",
    "https://nas.home/x",
    "http://other.home/x",
  ]) {
    await assert.rejects(checkEndpoint(token, { allowedHosts, resolve }), EndpointRefused, token);
  }
  // Listing a name never opens link-local addresses, such as a metadata service.
  const metadata = { allowedHosts, resolve: async () => answers("169.254.169.254") };
  await assert.rejects(checkEndpoint("http://ntfy.home/x", metadata), EndpointRefused);
});

test("does not follow redirects", async () => {
  await withPushServer(
    (_request, response) => response.writeHead(307, { location: "/second" }).end(),
    async ({ port, requests }) => {
      const provider = createUnifiedPushProvider({ allowedHosts: allowed(`127.0.0.1:${port}`) });
      const result = await provider.deliver(wakeFor(`http://127.0.0.1:${port}/first`));
      assert.deepEqual(result, { ok: false, status: 307 });
      assert.deepEqual(
        requests.map((request) => request.url),
        ["/first"],
      );
    },
  );
});

test("gives up on a server that doesn't answer", async () => {
  await withPushServer(
    () => undefined,
    async ({ port }) => {
      const provider = createUnifiedPushProvider({
        allowedHosts: allowed(`127.0.0.1:${port}`),
        timeoutMs: 50,
      });
      const result = await provider.deliver(wakeFor(`http://127.0.0.1:${port}/x`));
      assert.deepEqual(result, { ok: false, status: 0 });
    },
  );
});

test("hangs up instead of reading an endless answer", async () => {
  let closed;
  const hungUp = new Promise((resolve) => {
    closed = resolve;
  });
  await withPushServer(
    (_request, response) => {
      response.on("close", closed);
      response.writeHead(200);
      const more = () => {
        while (!response.destroyed && response.write("x".repeat(64 * 1024)));
      };
      response.on("drain", more);
      more();
    },
    async ({ port }) => {
      const provider = createUnifiedPushProvider({ allowedHosts: allowed(`127.0.0.1:${port}`) });
      const result = await provider.deliver(wakeFor(`http://127.0.0.1:${port}/x`));
      assert.deepEqual(result, { ok: true, status: 200 });
      await hungUp;
    },
  );
});

test("the caller gets one answer for every refusal", async () => {
  const names = new Map([["inside.example.com", answers("10.0.0.5")]]);
  const provider = createUnifiedPushProvider({
    resolve: async (name) => {
      if (!names.has(name)) throw new Error("ENOTFOUND");
      return names.get(name);
    },
  });
  const server = createRelayServer({ token: "t", providers: { unifiedpush: provider } });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  try {
    const seen = new Set();
    for (const token of [
      "https://inside.example.com/",
      "https://unknown.example.com/",
      "https://127.0.0.1/",
      "http://93.184.215.14/",
      "not a url",
    ]) {
      const response = await fetch(`http://127.0.0.1:${server.address().port}/v1/wake`, {
        method: "POST",
        headers: { authorization: "Bearer t" },
        body: JSON.stringify(wakeFor(token)),
      });
      seen.add(`${response.status} ${await response.text()}`);
    }
    assert.deepEqual(
      [...seen],
      ['410 {"error":"endpoint-refused","message":"endpoint not accepted"}'],
    );
  } finally {
    server.close();
  }
});

test("reads the allowed hosts from the environment and names bad entries", () => {
  const warnings = [];
  const config = loadRelayConfig(
    {
      PUSH_RELAY_TOKEN: "secret",
      UNIFIEDPUSH_ENABLED: "1",
      UNIFIEDPUSH_ALLOWED_HOSTS: "ntfy.home:8080, http://wrong.home/, ",
    },
    { warn: (message) => warnings.push(message) },
  );
  assert.deepEqual([...config.providers.unifiedpush.allowedHosts], ["ntfy.home 8080"]);
  assert.equal(warnings.length, 1);
  assert.match(warnings[0], /ignoring "http:\/\/wrong\.home\/"/);
});
