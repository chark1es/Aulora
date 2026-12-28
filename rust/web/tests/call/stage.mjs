// What the trial needs around the browsers: the page under the policy of the
// real one, a way to LiveKit as the installer's proxy has it, grants, LiveKit
// itself, and faults on demand.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHmac } from "node:crypto";
import { openSync, readFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { createRequire } from "node:module";
import { networkInterfaces } from "node:os";
import { dirname, extname, join } from "node:path";

const here = import.meta.dirname;
const BESIDE = join(here, "../../crates/call/src");
export const PORT = 38500;
const LIVEKIT = { host: "127.0.0.1", port: 7880 };
// Public test values, the same as in livekit.yaml.
const KEY = "fixture";
const SECRET = "fixture-for-tests-only-0123456789";
const RELAY_SECRET = "fixture-not-secret";
const RELAY_IMAGE =
  "coturn/coturn:4.18.0-r0@sha256:bbefd3e1fdfdc0d58770fe01b581fd8b00d9f3a5580d00acb77cf719a6bc78e3";
const POLICY = [
  "default-src 'none'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "style-src 'self'",
  "font-src 'self'",
  "img-src 'self' blob:",
  "media-src 'self' blob:",
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");
const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
};

export const pause = (ms) => new Promise((done) => setTimeout(done, ms));

function sign(claims, secret = SECRET) {
  const part = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
  const body = `${part({ alg: "HS256", typ: "JWT" })}.${part(claims)}`;
  return `${body}.${createHmac("sha256", secret).update(body).digest("base64url")}`;
}

/** The address that browsers and LiveKit reach each other at. */
function address() {
  const all = Object.values(networkInterfaces()).flat();
  const own = all.find((each) => each.family === "IPv4" && !each.internal);
  if (!own) throw new Error("this machine has no address of its own");
  return own.address;
}

/** LiveKit's own client, as Aulora 1.x has it, to compare with. Bun decides where it is. */
function livekitClient() {
  const { resolve } = createRequire(join(here, "../../../../apps/web/package.json"));
  return join(dirname(resolve("livekit-client")), "livekit-client.esm.mjs");
}

export class Stage {
  /** Everybody in the trial: their room and what their next grants are. */
  #people = new Map();
  #lines = new Map();
  #refused = new Set();
  #blocked = false;

  constructor(dist, binary, log) {
    Object.assign(this, { dist, binary, log, address: address() });
  }

  async start() {
    await Promise.all([this.livekit(), this.relay()]);
    this.server = http.createServer((request, reply) => this.#answer(request, reply));
    this.server.on("upgrade", (request, socket, head) => this.#connect(request, socket, head));
    await new Promise((done) => this.server.listen(PORT, "127.0.0.1", done));
  }

  async stop() {
    this.media(true);
    this.process?.kill("SIGKILL");
    this.relayed?.kill("SIGKILL");
    if (this.contained) execFileSync("docker", ["rm", "-f", this.contained]);
    this.server.closeAllConnections();
    this.server.close();
    for (const lines of this.#lines.values()) for (const line of lines) line.end();
  }

  // LiveKit.

  async livekit() {
    const output = openSync(this.log, "a");
    const config = readFileSync(join(here, "livekit.yaml"), "utf8").replaceAll("ADDRESS", this.address);
    this.process = spawn(
      this.binary,
      ["--config-body", config, "--node-ip", this.address],
      { stdio: ["ignore", output, output] },
    );
    let ended = false;
    this.process.once("exit", () => (ended = true));
    for (let tries = 0; tries < 150; tries += 1) {
      const answers = await fetch(`http://${LIVEKIT.host}:${LIVEKIT.port}/`).then(
        (reply) => reply.ok,
        () => false,
      );
      if (answers) return;
      if (ended) break;
      await pause(100);
    }
    throw new Error(`LiveKit doesn't start:\n${readFileSync(this.log, "utf8").slice(-3000)}`);
  }

  /**
   * coturn, as a deployment runs it: in a container of its own, and with only
   * LiveKit's address allowed. TURNSERVER names a program instead, where there
   * are no containers.
   */
  async relay() {
    const options = [
      "--log-file=stdout",
      "--verbose",
      "--fingerprint",
      "--lt-cred-mech",
      "--use-auth-secret",
      `--static-auth-secret=${RELAY_SECRET}`,
      "--realm=aulora",
      "--stale-nonce=600",
      "--listening-port=3478",
      "--no-tls",
      "--min-port=49160",
      // More than a deployment, because everybody in the trial is new.
      "--max-port=49999",
      "--no-tcp-relay",
      "--no-multicast-peers",
      "--denied-peer-ip=10.0.0.0-10.255.255.255",
      "--denied-peer-ip=172.16.0.0-172.31.255.255",
      "--denied-peer-ip=192.168.0.0-192.168.255.255",
      `--allowed-peer-ip=${this.address}`,
    ];
    if (process.env.TURNSERVER) {
      const output = openSync(this.log.replace("livekit-", "relay-"), "a");
      this.relayed = spawn(process.env.TURNSERVER, ["-n", ...options], {
        stdio: ["ignore", output, output],
      });
    } else {
      const ports = ["-p", "3478:3478/udp", "-p", "3478:3478/tcp"];
      const run = ["run", "-d", ...ports, RELAY_IMAGE, ...options];
      this.contained = execFileSync("docker", run, { encoding: "utf8" }).trim();
    }
    for (let tries = 0; tries < 100; tries += 1) {
      const answers = await new Promise((done) => {
        const socket = net.connect(3478, this.address);
        socket.once("connect", () => (socket.destroy(), done(true)));
        socket.once("error", () => done(false));
      });
      if (answers) return;
      await pause(100);
    }
    throw new Error("the relay doesn't start");
  }

  /** The last lines of what the relay says. */
  relayed_log(lines = 60) {
    if (!this.contained) return "";
    const { stdout, stderr } = spawnSync("docker", ["logs", "--tail", String(lines), this.contained], {
      encoding: "utf8",
    });
    return `${stdout}${stderr}`;
  }

  /** What the Aulora server answers to `calls.relay`. */
  #relays(user) {
    const username = `${Math.floor(Date.now() / 1000) + 3600}:${user}`;
    const credential = createHmac("sha1", RELAY_SECRET).update(username).digest("base64");
    const urls = ["udp", "tcp"].map((kind) => `turn:${this.address}:3478?transport=${kind}`);
    return [{ urls, username, credential }];
  }

  async crash() {
    const gone = new Promise((done) => this.process.once("exit", done));
    this.process.kill("SIGKILL");
    await gone;
  }

  /** What the Aulora server asks of LiveKit about a room. */
  async room(method, body) {
    const token = sign({
      iss: KEY,
      exp: Math.floor(Date.now() / 1000) + 60,
      video: { roomAdmin: true, roomList: true, room: body.room },
    });
    const reply = await fetch(
      `http://${LIVEKIT.host}:${LIVEKIT.port}/twirp/livekit.RoomService/${method}`,
      {
        method: "POST",
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body: JSON.stringify(body),
      },
    );
    if (!reply.ok) throw new Error(`${method}: ${reply.status} ${await reply.text()}`);
    return reply.json();
  }

  async present(room) {
    return (await this.room("ListParticipants", { room })).participants ?? [];
  }

  // Grants.

  expect(name, room, identity = name) {
    if (!this.#people.has(name)) this.#people.set(name, { room, identity, next: [] });
  }

  /** The next grants, in order: seconds that they are valid for, or `refused`, or `forged`. */
  next(name, ...grants) {
    this.#people.get(name).next.push(...grants);
  }

  #grant(name) {
    const person = this.#people.get(name);
    if (!person) return null;
    const next = person.next.shift() ?? 600;
    if (next === "refused") return null;
    const now = Math.floor(Date.now() / 1000);
    const claims = {
      iss: KEY,
      sub: person.identity,
      nbf: now - 300,
      exp: now + (next === "forged" ? 600 : next),
      video: {
        roomJoin: true,
        room: person.room,
        canPublish: true,
        canSubscribe: true,
        canPublishData: false,
      },
    };
    const token = sign(claims, next === "forged" ? "another-secret-for-tests-0123456789" : SECRET);
    return { path: "/livekit", token, relays: this.#relays(person.identity) };
  }

  // The page and the way to LiveKit.

  #answer(request, reply) {
    const url = new URL(request.url, `http://localhost:${PORT}`);
    if (url.pathname.startsWith("/livekit/")) return this.#forward(request, reply);
    if (url.pathname === "/test/grant") {
      const grant = this.#grant(url.searchParams.get("name"));
      reply.writeHead(grant ? 200 : 403, { "content-type": "application/json" });
      return reply.end(JSON.stringify(grant));
    }
    const path = url.pathname === "/" ? "/page.html" : url.pathname;
    // It begins, and the rest never comes.
    if (path === "/engine/stuck.wasm") {
      reply.writeHead(200, { "content-type": "application/wasm", "cache-control": "no-store" });
      return reply.write("\0asm");
    }
    const engine = path.match(/^\/engine\/([\w.]+)$/);
    const theirs = path === "/livekit-client.mjs";
    // Parts of the engine, but files of their own beside the page.
    const beside = ["/voice.js", "/cover.js"].includes(path);
    if (!engine && !theirs && !beside && !["/page.html", "/page.js", "/clock.js"].includes(path)) {
      return reply.writeHead(404).end();
    }
    try {
      const file = engine ? join(this.dist, engine[1]) : theirs ? livekitClient() : join(beside ? BESIDE : here, path);
      const body = readFileSync(file);
      reply.writeHead(200, {
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
        "content-security-policy": POLICY,
        "cache-control": "no-store",
      });
      reply.end(body);
    } catch (error) {
      console.log(`${path} isn't there: ${error.message}`);
      reply.writeHead(404).end();
    }
  }

  static identity(url) {
    const token = new URL(url, "http://localhost").searchParams.get("access_token") ?? "";
    try {
      return JSON.parse(Buffer.from(token.split(".")[1], "base64url").toString()).sub;
    } catch {
      return "";
    }
  }

  #forward(request, reply) {
    if (this.#refused.has(Stage.identity(request.url))) return request.socket.destroy();
    const path = request.url.slice("/livekit".length);
    const passed = http.request({ ...LIVEKIT, path, headers: request.headers }, (answer) => {
      reply.writeHead(answer.statusCode, answer.headers);
      answer.pipe(reply);
    });
    passed.on("error", () => reply.writeHead(502).end());
    passed.end();
  }

  #connect(request, client, head) {
    const identity = Stage.identity(request.url);
    client.on("error", () => {});
    if (this.#refused.has(identity)) return client.destroy();
    const upstream = net.connect(LIVEKIT, () => {
      const path = request.url.slice("/livekit".length);
      const headers = [];
      for (let at = 0; at < request.rawHeaders.length; at += 2) {
        headers.push(`${request.rawHeaders[at]}: ${request.rawHeaders[at + 1]}`);
      }
      upstream.write(`GET ${path} HTTP/1.1\r\n${headers.join("\r\n")}\r\n\r\n`);
      if (head.length) upstream.write(head);
      client.pipe(upstream);
      upstream.pipe(client);
    });
    upstream.on("error", () => client.destroy());
    client.on("close", () => upstream.destroy());
    upstream.on("close", () => client.destroy());
    const line = {
      end: () => (client.destroy(), upstream.destroy()),
      // Nothing arrives any more, and nobody says so.
      hold: () => {
        client.unpipe(upstream);
        upstream.unpipe(client);
        client.pause();
        upstream.pause();
      },
    };
    this.#lines.set(identity, [...(this.#lines.get(identity) ?? []), line]);
  }

  // Faults.

  /** Ends the signalling connections of somebody without a goodbye. */
  cut(identity) {
    for (const line of this.#lines.get(identity) ?? []) line.end();
    this.#lines.delete(identity);
  }

  hold(identity) {
    for (const line of this.#lines.get(identity) ?? []) line.hold();
    this.#lines.delete(identity);
  }

  refuse(identity, refused) {
    if (refused) this.#refused.add(identity);
    else this.#refused.delete(identity);
  }

  /** Lets sound and pictures through, or nothing of it, for everybody. */
  media(open) {
    if (this.#blocked === !open) return;
    this.#blocked = !open;
    const sudo = (args, input) =>
      execFileSync("sudo", ["-n", ...args], { input, stdio: ["pipe", "ignore", "pipe"] });
    if (process.platform === "darwin") {
      if (open) return sudo(["pfctl", "-d"]);
      const ports = "port { 7881, 7882, 3478 }";
      const rules = ["udp", "tcp"].flatMap((kind) => [
        `block drop quick proto ${kind} from any to any ${ports}`,
        `block drop quick proto ${kind} from any ${ports} to any`,
      ]);
      sudo(["pfctl", "-f", "-"], `${rules.join("\n")}\n`);
      return sudo(["pfctl", "-e"]);
    }
    for (const kind of ["udp", "tcp"]) {
      for (const end of ["--dport", "--sport"]) {
        const rule = ["-p", kind, "-m", "multiport", end, "7881,7882,3478", "-j", "DROP"];
        sudo(["iptables", open ? "-D" : "-I", "OUTPUT", ...rule]);
      }
    }
  }
}
