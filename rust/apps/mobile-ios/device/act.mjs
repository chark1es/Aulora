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
// The answer has what the server returned, or status 500 and why it refused.
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { pathToFileURL } from "node:url";

const SITE = "https://localhost:38443";
// As in people.mjs of the Android app.
const PASSWORD = "a-long-Fixture-passphrase-1";
export const PEOPLE = { mira: "owner@example.test", theo: "theo@example.test" };

async function post(path, data, token) {
  const headers = { "content-type": "application/json" };
  if (token) headers.authorization = `Bearer ${token}`;
  const answer = await fetch(`${SITE}${path}`, {
    method: "POST",
    headers,
    body: JSON.stringify(data),
  });
  const text = await answer.text();
  if (!answer.ok) throw new Error(`${path}: ${answer.status} ${text}`);
  return JSON.parse(text);
}

/** Someone who is signed in, with their ID, and what they can do. */
export async function person(name) {
  const email = PEOPLE[name];
  if (!email) throw new Error(`nobody is called ${name}`);
  const session = await post("/v2/auth/sign-in", { email, password: PASSWORD });
  if (!session.token) throw new Error(`the server gave ${name} no token`);
  const run = (command, args) =>
    post("/v2/command", { op: randomUUID(), epoch: Date.now(), name: command, args }, session.token);
  return { user: session.user, run };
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
    const { who, command, args = {} } = JSON.parse(body);
    people[who] ??= await person(who);
    return JSON.stringify(await people[who].run(command, named(args, ids)));
  };
  const server = createServer(async (request, response) => {
    try {
      const said = await act(request);
      response.writeHead(200, { "content-type": "application/json" }).end(said);
    } catch (why) {
      response.writeHead(500, { "content-type": "text/plain; charset=utf-8" }).end(why.message);
    }
  });
  server.listen(PORT, "127.0.0.1", () => console.log("act.mjs listens"));
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [file, who, command, args = "{}"] = process.argv.slice(2);
  const ids = JSON.parse(readFileSync(file, "utf8"));
  if (who === "--listen") {
    listen(ids);
  } else {
    const { run } = await person(who);
    console.log(JSON.stringify(await run(command, named(JSON.parse(args), ids))));
  }
}
