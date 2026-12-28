// Fills the server on the web tests' stage for the device checks: a workspace, someone in
// it, and someone who isn't yet. Everyone and everything here is made up.
// checks/server.rs uses the same names.
//
// With a file's name, it says there where the two of them write and call each other, and which
// channel files go to.
//
// Needs NODE_EXTRA_CA_CERTS with the authority of the stage's certificate.
// mira.mjs, and act.mjs of the iPhone's checks, take the password and `post` from here.
import { randomUUID } from "node:crypto";
import { realpathSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const SITE = "https://localhost:38443";
export const PASSWORD = "a-long-Fixture-passphrase-1";

export async function post(path, data, token) {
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
const run = (person, name, args) =>
  post("/v2/command", { op: randomUUID(), epoch: Date.now(), name, args }, person.token);

/** The code of the letter to an address, which can take a moment. */
async function mailed(to) {
  for (let tries = 0; tries < 60; tries++) {
    const letters = await post("/test/mail", { to });
    const code = letters.map((letter) => /^\s*(\d{8})\s*$/m.exec(letter)?.[1]).find(Boolean);
    if (code) return code;
    await new Promise((done) => setTimeout(done, 500));
  }
  throw new Error(`no code was mailed to ${to}`);
}

async function register(name, email) {
  const { proof } = await post("/v2/auth/register", { email, password: PASSWORD, name });
  return post("/v2/auth/verify", { proof, code: await mailed(email) });
}

async function fill() {
  const email = "owner@example.test";
  const owner = await post("/v2/setup/claim", {
    token: "fixture-setup-token",
    workspace: "Ridgeline",
    email,
    password: PASSWORD,
    name: "Mira Solen",
  });
  if (!owner.token) throw new Error("the server gave a client that isn't a browser no token");
  const mail = {
    provider: "smtp",
    sender: "Ridgeline <aulora@example.test>",
    host: "127.0.0.1",
    port: 38025,
    tls: "none",
  };
  await post("/v2/admin/mail", mail, owner.token);
  await post("/v2/admin/mail/test", { to: email }, owner.token);

  // Whoever signs up now is in the workspace at once.
  await run(owner, "access.update_settings", { signupEnabled: true, inviteOnly: false });
  const theo = await register("Theo Park", "theo@example.test");
  const category = await run(owner, "access.create_category", { name: "Trips" });
  const ridge = await run(owner, "access.create_channel", {
    kind: "text",
    name: "north-ridge",
    topic: "Huts and maps",
    category,
  });
  await run(owner, "access.create_channel", { kind: "text", name: "owners-only", private: true });
  const channel = await run(owner, "access.open_direct", { users: [theo.user] });
  const [file] = process.argv.slice(2);
  if (file) writeFileSync(file, JSON.stringify({ channel, ridge }));

  await run(owner, "chat.send", { channel: ridge, body: "The hut is open until October." });

  // And from now on only with an invite.
  await run(owner, "access.update_settings", { inviteOnly: true });
  await register("Nora Finch", "nora@example.test");
  await run(owner, "access.create_invite", { kind: "code", code: "HUTS-2026", maxUses: 1 });
  console.log("the workspace is ready for the device checks");
}

// Not when another script only takes something from here.
if (realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) await fill();
