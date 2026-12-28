// Does something on the checks' server as one of its people, to see what the app makes of it:
// a note that somebody else changes, or a right that goes. server.sh has filled the server.
//
// usage: act.mjs <file with the IDs> <person> <command> [<arguments as JSON>]
//   act.mjs ids.json mira notes.delete '{"note": "@short"}'
//   act.mjs ids.json mira access.unassign_role '{"user": "@theo", "role": "@notes"}'
// A text that begins with @ stands for an ID of that name in the file. What the server
// returns is printed. Needs NODE_EXTRA_CA_CERTS with the authority of the server.
//
// usage: act.mjs <file with the IDs> --listen
// Takes the same from a check while the app is open, only on this machine:
//   POST http://127.0.0.1:38444/act {"who": "mira", "command": "notes.delete", "args": {…}}
// The answer has what the server returned, or status 500 and why it refused. In place of the
// command, a check can ask a question, or for the bytes of a file that was sent:
//   {"who": "mira", "query": "chat.history", "args": {…}}
//   {"who": "mira", "file": "<ID of the attachment>"}
// or for those of a file in Drive:
//   {"who": "mira", "content": {"file": "<its ID>", "revision": 1}}
import { randomUUID } from "node:crypto";
import { readFileSync, realpathSync } from "node:fs";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";

import { PASSWORD, post, SITE } from "../../mobile-android/device/server/people.mjs";

/** Whom people.mjs has made. */
export const PEOPLE = { mira: "owner@example.test", theo: "theo@example.test" };

/** Someone who is signed in, with their ID, and what they can do and see. */
export async function person(name) {
  const email = PEOPLE[name];
  if (!email) throw new Error(`nobody is called ${name}`);
  const session = await post("/v2/auth/sign-in", { email, password: PASSWORD });
  if (!session.token) throw new Error(`the server gave ${name} no token`);
  const run = (command, args) =>
    post("/v2/command", { op: randomUUID(), epoch: Date.now(), name: command, args }, session.token);
  const ask = (query, args) => post(`/v2/query/${query}`, args, session.token);
  const bytes = async (url) => {
    const headers = { authorization: `Bearer ${session.token}` };
    const answer = await fetch(new URL(url, SITE), { headers });
    if (!answer.ok) throw new Error(`the bytes for ${name}: ${answer.status}`);
    return Buffer.from(await answer.arrayBuffer());
  };
  const file = async (id) => {
    const [found] = await ask("attachments.get", { ids: [id] });
    if (!found) throw new Error(`${name} can't see the file ${id}`);
    return bytes(found.url);
  };
  /** Of one version of a file in Drive. */
  const content = async (version) => bytes(await ask("files.content", version));
  /** A file for a message in this channel. It has to be small enough for one part. */
  const upload = async (channel, about, bytes) => {
    const place = { kind: "channel", id: channel };
    const { id } = await run("attachments.start", { place, size: bytes.length, ...about });
    const headers = { authorization: `Bearer ${session.token}` };
    const sent = await fetch(`${SITE}/v2/attachments/${id}/original/0`, {
      method: "PUT",
      headers,
      body: bytes,
    });
    if (!sent.ok) throw new Error(`the upload of ${about.name}: ${sent.status}`);
    return run("attachments.finish", { id });
  };
  return { user: session.user, run, ask, file, content, upload };
}

/** The same with IDs in place of their names. */
function named(value, ids) {
  if (typeof value === "string" && value.startsWith("@")) {
    const id = ids[value.slice(1)];
    if (!id) throw new Error(`there is no ID for ${value}`);
    return id;
  }
  if (Array.isArray(value)) return value.map((one) => named(one, ids));
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.entries(value).map(([key, one]) => [key, named(one, ids)]));
}

/** `server.rs` has the same. */
const PORT = 38444;

function listen(ids) {
  // Each signs in only once.
  const people = {};
  const act = async (request) => {
    if (request.method !== "POST" || request.url !== "/act") throw new Error("only POST /act");
    let body = "";
    for await (const part of request.setEncoding("utf8")) body += part;
    const { who, command, query, file, content, args = {} } = JSON.parse(body);
    people[who] ??= await person(who);
    const { run, ask, ...own } = people[who];
    if (file) return own.file(file);
    if (content) return own.content(content);
    const said = query ? ask(query, named(args, ids)) : run(command, named(args, ids));
    return JSON.stringify(await said);
  };
  const server = createServer(async (request, response) => {
    try {
      const said = await act(request);
      response.writeHead(200, { "content-type": "application/octet-stream" }).end(said);
    } catch (why) {
      response.writeHead(500, { "content-type": "text/plain; charset=utf-8" }).end(why.message);
    }
  });
  server.listen(PORT, "127.0.0.1", () => console.log("act.mjs listens"));
}

if (realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [file, who, command, args = "{}"] = process.argv.slice(2);
  const ids = JSON.parse(readFileSync(file, "utf8"));
  if (who === "--listen") {
    listen(ids);
  } else {
    const { run } = await person(who);
    console.log(JSON.stringify(await run(command, named(JSON.parse(args), ids))));
  }
}
