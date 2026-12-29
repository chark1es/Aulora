// Puts the real server on a stage: a new database, HTTPS in front as an
// installer has it, a mail relay that keeps every letter, an identity provider,
// and faults on demand under /test/. For browser tests only.
//
// usage: stage.mjs <dist> <certificate> <key> <server binary>
//        stage.mjs --check <server binary>, which ends once the server is ready
// PG_CONTAINER names the Docker container with Postgres. Where there is no Docker, PSQL is
// the program itself, for a Postgres on PG_PORT that asks nobody for a password.
import { execFileSync, spawn } from "node:child_process";
import { createECDH, createHash, createSign, generateKeyPairSync, randomBytes } from "node:crypto";
import { existsSync, readFileSync, statSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import net from "node:net";
import { extname, join, normalize } from "node:path";

const args = process.argv.slice(2);
const onlyCheck = args[0] === "--check";
const [dist, certificate, key, binary] = onlyCheck ? [, , , args[1]] : args;
const SITE = "https://localhost:38443";
const SERVER = { host: "127.0.0.1", port: 38200 };
/** livekit.sh starts it. */
const LIVEKIT = { host: "127.0.0.1", port: 7880 };
const PROVIDER = "http://localhost:38400";
const MAIL = 38025;
const FILES = 38390;
const PDFIUM =
  process.env.PDFIUM_LIBRARY ?? join(import.meta.dirname, "../../pdfium/libpdfium.so");

// The database, with an owner of the tables and a role that serves.

const database = `web_${randomBytes(6).toString("hex")}`;
const sql = (text, base = "postgres") =>
  execFileSync(
    process.env.PSQL ?? "docker",
    [
      ...(process.env.PSQL
        ? ["-h", "127.0.0.1", "-p", process.env.PG_PORT ?? "55432"]
        : ["exec", "-i", process.env.PG_CONTAINER ?? "web-pg", "psql"]),
      ...["-qU", "postgres", "-d", base],
    ],
    { input: `\\set ON_ERROR_STOP on\n${text}`, stdio: ["pipe", "inherit", "inherit"] },
  );
const answer = (text, base) =>
  execFileSync(
    process.env.PSQL ?? "docker",
    [
      ...(process.env.PSQL
        ? ["-h", "127.0.0.1", "-p", process.env.PG_PORT ?? "55432"]
        : ["exec", "-i", process.env.PG_CONTAINER ?? "web-pg", "psql"]),
      ...["-qAtU", "postgres", "-d", base],
    ],
    { input: `\\set ON_ERROR_STOP on\n${text}`, stdio: ["pipe", "pipe", "inherit"] },
  )
    .toString()
    .trim();
sql(`
  DO $$ BEGIN
    CREATE ROLE web_owner LOGIN PASSWORD 'fixture';
    CREATE ROLE web_server LOGIN PASSWORD 'fixture';
  EXCEPTION WHEN duplicate_object THEN NULL; END $$;
`);
sql(`CREATE DATABASE ${database} OWNER web_owner;`);
const url = (role) =>
  `postgres://${role}:fixture@127.0.0.1:${process.env.PG_PORT ?? 55432}/${database}`;

/** For pushes. They are of this run only. */
const vapid = createECDH("prime256v1");
vapid.generateKeys();

let server;
/** The tests send more than a person does, so the limit is only there for one
 * that is about it. */
let limited = false;
/** Whether the server knows of LiveKit. Most tests are about one without calls. */
let calls = false;
function launch() {
  const own = spawn(binary, [], {
    stdio: ["ignore", "inherit", "inherit"],
    env: {
      PATH: process.env.PATH,
      HOME: process.env.HOME,
      DATABASE_URL: url("web_server"),
      AULORA_MIGRATION_DATABASE_URL: url("web_owner"),
      AULORA_SITE_URL: SITE,
      AULORA_LISTEN: `${SERVER.host}:${SERVER.port}`,
      AULORA_TRUSTED_PROXIES: "127.0.0.1",
      // Public test material: 32 zero bytes.
      AULORA_ENCRYPTION_KEY: Buffer.alloc(32).toString("base64"),
      SETUP_TOKEN: "fixture-setup-token",
      S3_ENDPOINT_URL: `http://127.0.0.1:${FILES}`,
      S3_BUCKET: "aulora",
      S3_ACCESS_KEY: "fixture",
      S3_SECRET_KEY: "fixture-secret",
      AUTH_RATE_LIMIT_MAX: "100000",
      VAPID_PUBLIC_KEY: vapid.getPublicKey("base64url"),
      VAPID_PRIVATE_KEY: vapid.getPrivateKey("base64url"),
      VAPID_SUBJECT: "mailto:operator@example.test",
      AULORA_HOSTED_BOTS: "true",
      BOT_RUNNER_TOKEN: "fixture-runner-token",
      // It draws the pages of a PDF. Without it, only the tests about them fail.
      PDFIUM_LIBRARY: PDFIUM,
      OIDC_DISPLAY_NAME: "Trail SSO",
      OIDC_ISSUER: PROVIDER,
      OIDC_DISCOVERY_URL: `${PROVIDER}/.well-known/openid-configuration`,
      OIDC_CLIENT_ID: "aulora",
      OIDC_CLIENT_SECRET: "fixture-secret",
      // Never used at GitHub: the tests answer in its place.
      GITHUB_APP_CLIENT_ID: "fixture-app",
      GITHUB_APP_CLIENT_SECRET: "fixture-secret",
      ...(limited ? {} : { SEND_RATE_LIMIT: "100000" }),
      // The key is the public test value of tests/call/livekit.yaml.
      ...(calls && {
        LIVEKIT_API_URL: `http://${LIVEKIT.host}:${LIVEKIT.port}`,
        LIVEKIT_API_KEY: "fixture",
        LIVEKIT_API_SECRET: "fixture-for-tests-only-0123456789",
      }),
    },
  });
  own.on("exit", (code) => {
    if (own !== server) return;
    console.error(`the server ended with ${code}`);
    process.exit(1);
  });
  server = own;
}
launch();
/** Starts it again with or without its own limit for messages. */
async function limit(real) {
  if (limited === real) return;
  limited = real;
  await relaunch();
}
/** The same with or without calls. */
async function connect(on) {
  if (calls === on) return;
  calls = on;
  await relaunch();
}
async function relaunch() {
  const old = server;
  const ended = new Promise((done) => old.once("exit", done));
  server = null;
  old.kill("SIGKILL");
  await ended;
  launch();
  await ready();
}
async function ready() {
  for (let tries = 0; ; tries++) {
    const answer = await fetch(`http://${SERVER.host}:${SERVER.port}/health/ready`).then(
      ({ ok }) => ok,
      () => false,
    );
    if (answer) return;
    if (tries > 240) throw new Error("the server didn't start");
    await new Promise((done) => setTimeout(done, 250));
  }
}
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    const own = server;
    server = null;
    own?.kill();
    process.exit(0);
  });
}

// Mail. It speaks just enough SMTP for one relay without encryption.

const letters = [];
net
  .createServer((socket) => {
    let text = "";
    let letter = null;
    const say = (line) => socket.write(`${line}\r\n`);
    say("220 stage");
    socket.on("error", () => {});
    socket.on("data", (data) => {
      text += data.toString("utf8");
      for (;;) {
        const mark = letter?.open ? "\r\n.\r\n" : "\r\n";
        const end = text.indexOf(mark);
        if (end < 0) return;
        const line = text.slice(0, end);
        text = text.slice(end + mark.length);
        if (letter?.open) {
          letters.push({ to: letter.to, body: readable(line) });
          letter = null;
          say("250 kept");
          continue;
        }
        const verb = line.slice(0, 4).toUpperCase();
        if (verb === "RCPT") letter = { to: /<(.*?)>/.exec(line)[1], open: false };
        if (verb === "DATA") {
          letter.open = true;
          say("354 go on");
        } else if (verb === "QUIT") {
          say("221 bye");
          socket.end();
        } else {
          say("250 ok");
        }
      }
    });
  })
  .listen(MAIL, "127.0.0.1");

/** The parts of a mail as text, whatever their encoding is. */
function readable(mail) {
  const parts = mail.split(/\r\n--[^\r\n]+/);
  return parts
    .map((part) => {
      const [head, ...rest] = part.split("\r\n\r\n");
      const body = rest.join("\r\n\r\n");
      if (/base64/i.test(head)) return Buffer.from(body, "base64").toString("utf8");
      if (/quoted-printable/i.test(head)) {
        const bytes = body
          .replace(/=\r\n/g, "")
          .replace(/=([0-9A-F]{2})/g, (_, hex) => String.fromCharCode(Number.parseInt(hex, 16)));
        return Buffer.from(bytes, "latin1").toString("utf8");
      }
      return part;
    })
    .join("\n");
}

// The identity provider. Whoever arrives is the person that a test chose.

const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
let person = { sub: "sso-1", email: "sso@example.test", name: "Sam Vale", email_verified: true };
const visits = new Map();
const encode = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
const token = (claims) => {
  const text = `${encode({ alg: "RS256", kid: "stage", typ: "JWT" })}.${encode(claims)}`;
  return `${text}.${createSign("RSA-SHA256").update(text).sign(privateKey, "base64url")}`;
};
const json = (response, value, status = 200) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(value));
};
const read = async (request) => {
  const parts = [];
  for await (const part of request) parts.push(part);
  return Buffer.concat(parts);
};
http
  .createServer(async (request, response) => {
    const at = new URL(request.url, PROVIDER);
    if (at.pathname === "/.well-known/openid-configuration") {
      return json(response, {
        issuer: PROVIDER,
        authorization_endpoint: `${PROVIDER}/authorize`,
        token_endpoint: `${PROVIDER}/token`,
        jwks_uri: `${PROVIDER}/keys`,
      });
    }
    if (at.pathname === "/keys") {
      const own = { ...publicKey.export({ format: "jwk" }), kid: "stage", alg: "RS256", use: "sig" };
      return json(response, { keys: [own] });
    }
    if (at.pathname === "/authorize") {
      const get = (name) => at.searchParams.get(name);
      const code = randomBytes(12).toString("hex");
      visits.set(code, { nonce: get("nonce"), challenge: get("code_challenge"), person });
      const back = new URL(get("redirect_uri"));
      back.searchParams.set("code", code);
      back.searchParams.set("state", get("state"));
      response.writeHead(302, { location: back.href });
      return response.end();
    }
    if (at.pathname === "/token") {
      const form = new URLSearchParams((await read(request)).toString());
      const visit = visits.get(form.get("code"));
      visits.delete(form.get("code"));
      const proof = createHash("sha256").update(form.get("code_verifier") ?? "").digest("base64url");
      if (!visit || proof !== visit.challenge) return json(response, { error: "invalid_grant" }, 400);
      const now = Math.floor(Date.now() / 1000);
      const claims = { ...visit.person, iss: PROVIDER, aud: "aulora", nonce: visit.nonce };
      return json(response, {
        access_token: "fixture",
        token_type: "Bearer",
        id_token: token({ ...claims, iat: now, exp: now + 300 }),
      });
    }
    return json(response, {}, 404);
  })
  .listen(38400, "127.0.0.1");

// Where the server keeps files: as much of S3 as it uses, in memory.

const objects = new Map();
const escaped = (text) => text.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
http
  .createServer(async (request, response) => {
    const at = new URL(request.url, `http://127.0.0.1:${FILES}`);
    const key = decodeURIComponent(at.pathname).replace(/^\/aulora\/?/, "");
    const end = (status, body = "", head = {}) => {
      response.writeHead(status, { "content-length": Buffer.byteLength(body), ...head });
      response.end(body);
    };
    if (request.method === "PUT") {
      const body = await read(request);
      if (objects.has(key) && request.headers["if-none-match"]) return end(412);
      objects.set(key, body);
      return end(200, "", { etag: '"fixture"' });
    }
    if (request.method === "DELETE") return end(objects.delete(key) ? 204 : 404);
    if (key === "") {
      const prefix = at.searchParams.get("prefix") ?? "";
      const found = [...objects].filter(([name]) => name.startsWith(prefix));
      const list = found.map(
        ([name, body]) =>
          `<Contents><Key>${escaped(name)}</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified>` +
          `<ETag>"fixture"</ETag><Size>${body.length}</Size><StorageClass>STANDARD</StorageClass></Contents>`,
      );
      const inside = `<Name>aulora</Name><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated>${list.join("")}`;
      return end(200, `<?xml version="1.0"?><ListBucketResult>${inside}</ListBucketResult>`);
    }
    const body = objects.get(key);
    if (!body) return end(404);
    const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? "");
    if (!range || body.length === 0) return end(200, body);
    const to = Math.min(range[2] === "" ? Infinity : Number(range[2]), body.length - 1);
    const from = Number(range[1]);
    if (from > to) return end(416);
    return end(206, body.subarray(from, to + 1), {
      "content-range": `bytes ${from}-${to}/${body.length}`,
    });
  })
  .listen(FILES, "127.0.0.1");

// The front.

const headers = onlyCheck ? {} : JSON.parse(readFileSync(join(dist, "headers.json"), "utf8"));
const kinds = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ttf": "font/ttf",
  ".webmanifest": "application/manifest+json",
};
// As in rust/deploy/proxy/site.conf. GitHub and Google send people back to /oauth/.
const served = (path) =>
  ["/v2/", "/api/auth/", "/api/webhooks/", "/api/mcp", "/bots/", "/health/", "/oauth/"].some((start) => path.startsWith(start)) ||
  path === "/.well-known/aulora-v2.json";
/** The server believes this only because the stage is a trusted proxy. Each
 * request seems to come from elsewhere, so that no test uses up a limit. */
const somewhere = () => `10.${[...randomBytes(3)].join(".")}`;
/** Nothing gets through: `"all"`, or `"sync"` for the sockets only. */
let outage = false;
/** What pages say on their sockets is lost. They still hear the server. */
let mute = false;
/** Files with this in their name aren't here, as after a new release. */
let lost = null;
/** Such a file breaks off instead, as when the connection is lost. */
let cut = false;
/** Requests of pages to this path wait until it is null again. */
let held = null;
let waiting = [];
/**
 * While a test holds up what one account uploads: its session, the way of each part that came
 * since, and what lets them go. The browsers' own way to stop a request won't do: WebKit lets one
 * through at times while it holds another.
 */
let uploads = null;
const PART = /^\/v2\/attachments\/[^/]+\/original\//;
const session = (request) => /(?:^|; )__Host-aulora=([^;]+)/.exec(request.headers.cookie ?? "")?.[1];
/**
 * How long everything that a page asks for takes to get here, in milliseconds. Without `files`,
 * those of the client come at once. A browser fetches six at a time, and in its first seconds a
 * page loads so many that whatever it asks the server meanwhile waits behind them.
 */
let slow = 0;
let slowFiles = true;
const later = (go) => (slow ? setTimeout(go, slow) : go());
/** What pages asked for since a test looked last, also in an outage. */
let asked = [];
const sockets = new Set();
/** The lines to LiveKit, with the seat that each is for, and the seat that gets none now. */
const lines = new Map();
let out = null;
/** The way to LiveKit, as the installer's proxy has it. */
const toCalls = (request) => request.url.startsWith("/livekit/") && request.url.slice("/livekit".length);
/** For which seat a grant is. Its name at LiveKit says nothing about the person, and what
 * follows the `#` changes with each entry. */
function seatOf(request) {
  const grant = new URL(request.url, SITE).searchParams.get("access_token") ?? "";
  try {
    return JSON.parse(Buffer.from(grant.split(".")[1], "base64url").toString()).sub.split("#")[0];
  } catch {
    return "";
  }
}

function file(path, response) {
  const wanted = normalize(join(dist, decodeURIComponent(path)));
  const inside = wanted.startsWith(normalize(dist)) && existsSync(wanted);
  let found = inside && statSync(wanted).isFile() ? wanted : null;
  if (lost && path.includes(lost)) {
    if (cut) return response.destroy();
    found = null;
  }
  if (!found && /\.[^/]*$/.test(path)) {
    response.writeHead(404);
    return response.end();
  }
  found ??= join(dist, path === "/call/guest" ? "guest.html" : "index.html");
  const name = found.slice(normalize(dist).length).replace(/^\//, "");
  const group = headers[name.startsWith("assets/") ? "assets/" : name] ?? {};
  response.writeHead(200, { ...group, "content-type": kinds[extname(found)] ?? "text/plain" });
  return response.end(readFileSync(found));
}

/** The engine asks LiveKit why a line didn't open. */
function ask(request, response) {
  if (outage === "all" || seatOf(request) === out) return request.socket.destroy();
  const { method, headers } = request;
  const onward = http.request({ ...LIVEKIT, method, path: toCalls(request), headers }, (answer) => {
    response.writeHead(answer.statusCode, answer.headers);
    answer.pipe(response);
  });
  onward.on("error", () => response.writeHead(502).end());
  return request.pipe(onward);
}

/** Takes a part from the page, and keeps it from the server until the test lets it go. */
async function holdUp(request, response) {
  const own = uploads;
  own.parts.push(request.url);
  let gone = false;
  response.on("close", () => (gone = true));
  // Read at once, or nobody would notice that the page has given it up.
  const body = await read(request).catch(() => null);
  const passes = await own.end;
  if (gone || !body) return;
  if (passes) pass(request, response, body);
  else request.socket.destroy();
}

/** `body` is there if it was read already. */
function pass(request, response, body = null) {
  const isHeld = uploads && !body && request.method === "PUT" && PART.test(request.url);
  if (isHeld && session(request) === uploads.session) return holdUp(request, response);
  // The tests' own requests don't say what kind they are, and never wait.
  if (request.url.split("?")[0] === held && request.headers["sec-fetch-mode"]) {
    return waiting.push(() => pass(request, response));
  }
  asked.push(request.url);
  if (outage === "all") {
    response.writeHead(502);
    return response.end();
  }
  const onward = http.request(
    {
      ...SERVER,
      method: request.method,
      path: request.url,
      headers: { ...request.headers, "x-forwarded-for": somewhere() },
    },
    (answer) => {
      response.writeHead(answer.statusCode, answer.headers);
      answer.pipe(response);
    },
  );
  onward.on("error", () => {
    if (!response.headersSent) response.writeHead(502);
    response.end();
  });
  return body ? onward.end(body) : request.pipe(onward);
}

/** A text frame as a server sends it. */
function frame(value) {
  const body = Buffer.from(JSON.stringify(value));
  const head = body.length < 126 ? Buffer.from([0x81, body.length]) : Buffer.alloc(4);
  if (body.length >= 126) {
    head[0] = 0x81;
    head[1] = 126;
    head.writeUInt16BE(body.length, 2);
  }
  return Buffer.concat([head, body]);
}

async function control(name, request, response) {
  const text = (await read(request)).toString();
  const args = text ? JSON.parse(text) : {};
  if (name === "mail") {
    const own = letters.filter((letter) => letter.to === args.to);
    return json(response, own.map((letter) => letter.body));
  }
  if (name === "person") person = args;
  if (name === "mute") mute = args.on;
  if (name === "lose") [lost, cut] = [args.file ?? null, !!args.cut];
  if (name === "hold") {
    held = args.path ?? null;
    const now = waiting;
    waiting = [];
    for (const go of now) go();
  }
  // Holds up every part of a file that this account sends from now on, or lets them go: to the
  // server, or nowhere if they are `lost`. Without `on` it says which have come.
  if (name === "uploads") {
    const parts = uploads?.parts ?? [];
    if (args.on !== undefined) {
      uploads?.release(!args.lost);
      uploads = null;
    }
    if (args.on) {
      const own = session(request);
      if (!own) return json(response, "nobody is signed in", 409);
      let release;
      const end = new Promise((done) => (release = done));
      uploads = { session: own, parts: [], end, release };
    }
    return json(response, parts);
  }
  if (name === "slow") [slow, slowFiles] = [args.ms ?? 0, args.files ?? true];
  if (name === "limit") await limit(args.on);
  // For so many milliseconds this person can begin no upload, as after too many.
  if (name === "full") {
    const until = Date.now() + Number(args.ms);
    const key = `upload:${String(args.user).replace(/[^\w-]/g, "")}`;
    sql(
      `INSERT INTO rate_limits (key, tokens, at) VALUES ('${key}', 0, ${until})
       ON CONFLICT (key) DO UPDATE SET tokens = 0, at = ${until};`,
      database,
    );
  }
  // There is no push service here, so this takes its place: it takes every wake that is due or
  // was tried. One that the server only keeps for later hasn't left. The browser's half of a
  // push comes from the test.
  if (name === "pushed") {
    sql(
      `UPDATE wakes SET state = 'sent' WHERE state = 'waiting'
       AND (attempts > 0 OR next_at <= ${Date.now()});`,
      database,
    );
    const count = Number(answer("SELECT count(*) FROM wakes WHERE state = 'sent';", database));
    return json(response, { count });
  }
  if (name === "calls") await connect(args.on);
  // The lines of whoever came last to LiveKit end, and new ones don't get through while
  // they are out.
  if (name === "drop") {
    out = args.on ? [...lines.values()].at(-1) : null;
    if (args.on && !out) return json(response, "nobody has a line", 409);
    for (const [line, seat] of lines) if (seat === out) line.destroy();
  }
  // The call goes to another room, as when LiveKit doesn't put somebody out: here somebody who
  // never was there. Said again, it does nothing once the call has moved.
  if (name === "move") {
    sql(
      `INSERT INTO call_evictions (room, identity, at, barred)
       SELECT room, 'nobody#1', 0, true FROM calls WHERE status <> 'ended' AND room_generation = 1
       ON CONFLICT (room, identity) DO UPDATE SET at = 0, barred = true, done_at = NULL;
       UPDATE jobs SET run_at = 0 WHERE kind = 'calls.sweep' AND state = 'queued';`,
      database,
    );
  }
  if (name === "asked") {
    const list = asked;
    asked = [];
    return json(response, list);
  }
  if (name === "outage") {
    outage = args.on && (args.only ?? "all");
    if (outage) for (const socket of sockets) socket.destroy();
  }
  // Says something to every page as if the server had. Only while it is quiet:
  // a frame must not land inside another one.
  if (name === "say") for (const socket of sockets) socket.write(frame(args));
  return json(response, "ok");
}

const front = https.createServer(
  onlyCheck ? {} : { cert: readFileSync(certificate), key: readFileSync(key) },
  (request, response) => {
    const { pathname } = new URL(request.url, SITE);
    if (pathname.startsWith("/test/")) return control(pathname.slice(6), request, response);
    if (toCalls(request)) return ask(request, response);
    const answer = () => (served(pathname) ? pass(request, response) : file(pathname, response));
    // The tests' own requests don't say what kind they are, and are never slow.
    const isLate = request.headers["sec-fetch-mode"] && (slowFiles || served(pathname));
    return isLate ? later(answer) : answer();
  },
);
front.on("upgrade", (request, socket, head) => {
  const path = toCalls(request);
  const seat = path && seatOf(request);
  // Its address has the grant in it, which is no question of a page.
  if (!path) asked.push(request.url);
  if (outage || (path && seat === out)) return socket.destroy();
  const { host, port } = path ? LIVEKIT : SERVER;
  const onward = net.connect(port, host, () => {
    const said = [`GET ${path || request.url} HTTP/1.1`, `x-forwarded-for: ${somewhere()}`];
    for (let i = 0; i < request.rawHeaders.length; i += 2) {
      said.push(`${request.rawHeaders[i]}: ${request.rawHeaders[i + 1]}`);
    }
    onward.write(`${said.join("\r\n")}\r\n\r\n`);
    onward.write(head);
    if (path) {
      lines.set(socket, seat);
      socket.pipe(onward);
      onward.pipe(socket);
      return;
    }
    socket.on("data", (data) => {
      // All of them are as late as each other, so they stay in order.
      if (!mute) later(() => onward.write(data));
    });
    onward.pipe(socket);
    sockets.add(socket);
  });
  const end = () => {
    sockets.delete(socket);
    lines.delete(socket);
    socket.destroy();
    onward.destroy();
  };
  for (const one of [socket, onward]) one.on("error", end).on("close", end);
  return onward;
});

// Only once the server answers, so that the tests start with everything there.
await ready();
if (onlyCheck) {
  console.log("the server is ready");
  process.kill(process.pid, "SIGTERM");
} else {
  front.listen(38443, "127.0.0.1");
}
