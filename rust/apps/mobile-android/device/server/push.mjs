// Stands in for the push server of an app such as ntfy, which wakes the app on phones without
// Google's services: it keeps the last thing that somebody posts to an address, until a check
// asks for it there. checks/push.rs has the same port, and only this machine can reach it.
//
// It is one of the strict ones: a push has to be sealed, and to prove who sends it. It answers a
// check with the sender's key and the push in hexadecimal digits, or with 400 and what was wrong.
import { createPublicKey, verify } from "node:crypto";
import { createServer } from "node:http";

const PORT = 38446;
const pushes = new Map();

/** The key of whoever signed this, or nothing if it isn't signed for this address. */
function sender(authorization = "") {
  const [, token, key] = /^vapid t=([^,]+), k=([\w-]+)$/.exec(authorization) ?? [];
  if (token === undefined) return undefined;
  const [head, claims, signature] = token.split(".");
  const point = Buffer.from(key, "base64url");
  if (point.length !== 65) return undefined;
  const part = (from) => point.subarray(from, from + 32).toString("base64url");
  const jwk = { kty: "EC", crv: "P-256", x: part(1), y: part(33) };
  const isSigned = verify(
    "sha256",
    Buffer.from(`${head}.${claims}`),
    { key: createPublicKey({ key: jwk, format: "jwk" }), dsaEncoding: "ieee-p1363" },
    Buffer.from(signature, "base64url"),
  );
  const { aud } = JSON.parse(Buffer.from(claims, "base64url"));
  return isSigned && aud === `http://127.0.0.1:${PORT}` ? key : undefined;
}

createServer(async (request, response) => {
  if (request.method === "POST") {
    const parts = [];
    for await (const part of request) parts.push(part);
    const key = sender(request.headers.authorization);
    let wrong;
    if (request.headers["content-encoding"] !== "aes128gcm") wrong = "it isn't sealed";
    else if (key === undefined) wrong = "nobody has signed it";
    const push = wrong ?? `${key} ${Buffer.concat(parts).toString("hex")}`;
    pushes.set(request.url, { status: wrong ? 400 : 200, push });
    response.writeHead(wrong ? 400 : 201).end();
    return;
  }
  const { status = 404, push } = pushes.get(request.url) ?? {};
  response.writeHead(status).end(push);
}).listen(PORT, "127.0.0.1", () => console.log("push.mjs listens"));
