// Puts files into the workspace of the device checks, after people.mjs has made it: a table of
// Mira's in a channel, and a text of Theo's own. All of it is made up. checks/drive.rs looks for
// the same words, and so does drive.rs of the iPhone's checks. Files need a storage, which start.sh
// here and server.sh there give the server.
//
// usage: files.mjs <the file that people.mjs has written>
// Needs NODE_EXTRA_CA_CERTS with the authority of the server.
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";

import { PASSWORD, SITE, post } from "./people.mjs";

const HUTS = `Hut,Beds,Open,Price
Mera,12,May,40
Corno,30,June,55
`;
const PACKING = `Two ropes
A map of the ridge
`;

async function person(email) {
  const { token } = await post("/v2/auth/sign-in", { email, password: PASSWORD });
  if (!token) throw new Error(`the server gave ${email} no token`);
  const run = (name, args) =>
    post("/v2/command", { op: randomUUID(), epoch: Date.now(), name, args }, token);
  return { token, run };
}

async function add({ token, run }, name, text, place) {
  const bytes = Buffer.from(text);
  const about = { place: { kind: "own" }, name, mime: "text/plain", size: bytes.length };
  const { id } = await run("attachments.start", about);
  const answer = await fetch(`${SITE}/v2/attachments/${id}/original/0`, {
    method: "PUT",
    headers: { authorization: `Bearer ${token}` },
    body: bytes,
  });
  if (!answer.ok) throw new Error(`${name}: ${answer.status} ${await answer.text()}`);
  await run("attachments.finish", { id });
  const once = { save: randomUUID(), epoch: Date.now() };
  const file = randomUUID().replaceAll("-", "");
  await post("/v2/files/create", { file, once, name, format: "text", place, upload: id }, token);
}

const { ridge } = JSON.parse(readFileSync(process.argv[2], "utf8"));
const mira = await person("owner@example.test");
await add(mira, "huts.csv", HUTS, { kind: "channel", id: ridge });
const theo = await person("theo@example.test");
await add(theo, "packing.txt", PACKING, { kind: "private" });
console.log("the files are ready for the checks");
