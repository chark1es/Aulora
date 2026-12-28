// Runs one pinned 1.x client against the Rust adapter and records its traffic.
// `run.sh` copies this into that release's `apps/web`, so every import below is
// the code and the npm packages that the release shipped.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFileSync, writeFileSync } from "node:fs";
import * as core from "@aulora/core";
import { version as convexVersion } from "convex";
import { ConvexHttpClient } from "convex/browser";
import { ConvexReactClient } from "convex/react";
import { makeFunctionReference } from "convex/server";
import { createAuloraAuthClient } from "./src/lib/auth-client";

type Json = Record<string, any>;

const [binary, manifestPath, version, output] = process.argv.slice(2) as [
  string,
  string,
  string,
  string,
];
const build = JSON.parse(readFileSync(manifestPath, "utf8")).find(
  (entry: Json) => entry.version === version,
);
const lock = readFileSync("../../bun.lock", "utf8");
assert.equal(convexVersion, build.convex);
assert.ok(lock.includes(`"convex@${build.convex}"`) && lock.includes(build.integrity));
assert.ok(lock.includes(`"better-auth@${build.betterAuth}"`));

const publicConfig = makeFunctionReference<"query">("server:publicConfig");
const history = makeFunctionReference<"query">("messages:list");
const send = makeFunctionReference<"mutation">("messages:send");
const act = makeFunctionReference<"action">("files:download");
const message = { channelId: "synthetic", body: "synthetic" };
const refused = (error: { data?: unknown }) => String(error.data).includes("Aulora 2.0");

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

async function until(what: string, ready: () => boolean) {
  const deadline = Date.now() + 30_000;
  while (!ready()) {
    assert.ok(Date.now() < deadline, `timed out waiting for ${what}`);
    await sleep(20);
  }
}

// Recording. Values that change on every run are replaced.
let name = "Harbor";
let lastEvent = Date.now();
const http: Json[] = [];
const sockets: Json[][] = [];

function sanitize(raw: string): Json {
  const frame = JSON.parse(raw);
  if (frame.type === "Connect") {
    frame.sessionId = "00000000-0000-4000-8000-000000000000";
    frame.clientTs = 0;
    if (frame.maxObservedTimestamp !== undefined) frame.maxObservedTimestamp = "AAAAAAAAAAA=";
    if (frame.connectionCount > 0 && frame.lastCloseReason !== null) {
      frame.lastCloseReason = "closed";
    }
  }
  if (frame.type === "Authenticate" && frame.value !== undefined) frame.value = "synthetic";
  if (frame.type === "Transition") {
    frame.startVersion.ts = "AAAAAAAAAAA=";
    frame.endVersion.ts = "AAAAAAAAAAA=";
  }
  return frame;
}

function RecordingSocket(url: string) {
  const socket = new WebSocket(url);
  const events: Json[] = [];
  sockets.push(events);
  const record = (event: Json) => {
    if (events.length === 0) events.push({ config: name });
    events.push(event);
    lastEvent = Date.now();
  };
  const transmit = socket.send.bind(socket);
  socket.send = (data: any) => {
    record({ client: sanitize(data) });
    transmit(data);
  };
  socket.addEventListener("message", ({ data }) => {
    const frame = sanitize(String(data));
    if (frame.type !== "Ping") record({ server: frame });
  });
  return socket;
}

/** Sockets on which the client spoke. Attempts while the server is down are not. */
const spoken = () => sockets.filter((events) => events.length > 0);
/** Lets every answer arrive, so that recordings have one order. */
const settle = () => until("quiet", () => Date.now() - lastEvent > 300);

async function recordingFetch(input: any, init: any) {
  const response = await fetch(input, init);
  http.push({
    path: new URL(String(input)).pathname,
    request: JSON.parse(init.body),
    status: response.status,
    response: await response.clone().json(),
  });
  return response;
}

async function startServer(port: number) {
  const child = spawn(binary, [String(port), name], { stdio: ["pipe", "pipe", "inherit"] });
  const [line] = await once(child.stdout, "data");
  return {
    origin: String(line).trim(),
    rename(next: string) {
      name = next;
      spoken().at(-1)?.push({ config: next });
      child.stdin.write(`${next}\n`);
    },
    async stop() {
      const exited = once(child, "exit");
      child.kill("SIGKILL");
      await exited;
    },
  };
}

function checkConfig(config: any) {
  assert.equal(config.name, name);
  assert.equal(config.clientVersion.minClientVersion, "2.0.0");
  assert.notEqual(config.features, undefined);
  // Releases before 1.4.0 have no version gate.
  const gate = (core as Json).clientVersionState;
  if (gate !== undefined) assert.equal(gate(version, config.clientVersion), "required");
}

let server = await startServer(0);

// A new profile: this release's own strict parser and URL rules.
const discovered = await core.fetchWellKnown(server.origin);
assert.equal(discovered.apiVersion, 1);
const profile = core.createServerProfile(server.origin, discovered);
assert.equal(profile.convexUrl, server.origin);
assert.equal(profile.siteUrl, server.origin);

// HTTP.
const httpClient = new ConvexHttpClient(profile.convexUrl, {
  fetch: recordingFetch as typeof fetch,
  logger: false,
});
checkConfig(await httpClient.query(publicConfig, {}));
await assert.rejects(httpClient.query(history, {}), refused);
await assert.rejects(httpClient.mutation(send, message), refused);
await assert.rejects(httpClient.action(act, {}), refused);

// The live socket, with the options this release passes.
const client = new ConvexReactClient(profile.convexUrl, {
  ...(core as Json).CONVEX_AUTH_CLIENT_OPTIONS,
  webSocketConstructor: RecordingSocket as unknown as typeof WebSocket,
  logger: false,
});
let seen: any;
const subscribe = () => {
  const watch = client.watchQuery(publicConfig, {});
  return watch.onUpdate(() => {
    seen = watch.localQueryResult();
  });
};
let unsubscribe = subscribe();
await until("the public config", () => seen !== undefined);
checkConfig(seen);

// Refusals fail alone, on the same socket.
await assert.rejects(client.mutation(send, message), refused);
await assert.rejects(client.action(act, {}), refused);
await assert.rejects(client.query(history, {}), refused);
await settle();
assert.equal(spoken().length, 1);
assert.equal(client.connectionState().isWebSocketConnected, true);

// A changed config reaches the subscription, which can end and start again.
server.rename("Harbor renamed");
await until("the new name", () => seen.name === name);
checkConfig(seen);
unsubscribe();
await settle();
seen = undefined;
unsubscribe = subscribe();
await until("the config again", () => seen !== undefined);
await settle();
assert.equal(spoken().length, 1);

// A stale session: the token is refused, its refresh gets a 401 and the client
// goes on without an account instead of trying again.
const auth = createAuloraAuthClient(profile.siteUrl);
assert.equal((await auth.getSession()).error?.status, 401);
const provider = (core as Json).createProviderAuth?.(auth).client ?? auth;
const segment = (value: Json) => btoa(JSON.stringify(value)).replaceAll("=", "");
const stale = `${segment({ alg: "none" })}.${segment({ sub: "synthetic", iat: 1, exp: 901 })}.x`;
const signedIn: boolean[] = [];
let refreshes = 0;
client.setAuth(
  async ({ forceRefreshToken }) => {
    if (!forceRefreshToken) return stale;
    refreshes += 1;
    const { data, error } = await provider.convex.token();
    assert.equal(error?.status, 401);
    return data?.token ?? null;
  },
  (authenticated) => {
    signedIn.push(authenticated);
  },
);
await until("the refused token", () => signedIn.length > 0);
await until("an anonymous socket", () => spoken().length === 2);
await sleep(3_000);
assert.deepEqual(signedIn, [false]);
assert.equal(refreshes, 1);
assert.equal(spoken().length, 2);
server.rename("Harbor anonymous");
await until("the anonymous config", () => seen.name === name);
await settle();

// A restart: the client reconnects by itself, reads the config and has the write
// it queued while offline refused.
await server.stop();
await until("the disconnect", () => !client.connectionState().isWebSocketConnected);
const queued = assert.rejects(client.mutation(send, message), refused);
name = "Harbor restarted";
server = await startServer(Number(new URL(server.origin).port));
await queued;
await until("the config after a restart", () => seen.name === name);
checkConfig(seen);
await settle();
assert.equal(spoken().length, 3);
assert.equal(client.connectionState().hasInflightRequests, false);

await client.close();
await server.stop();

const sorted = (value: any): any => {
  if (Array.isArray(value)) return value.map(sorted);
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(
    Object.keys(value)
      .sort()
      .map((key) => [key, sorted(value[key])]),
  );
};
writeFileSync(output, `${JSON.stringify(sorted({ http, sockets: spoken() }), null, 1)}\n`);
console.log(`Aulora ${version} with convex ${convexVersion}: informed, and every write refused`);
process.exit(0);
