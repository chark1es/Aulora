// Where the checks' server keeps files: as much of S3 as it asks for, in memory. It is as strict
// about that as the store in backend/tests/bucket, because there is no Docker on these Macs, and
// so no MinIO as on the others.
//
// usage: bucket.mjs, which listens on http://127.0.0.1:59000 with one bucket
import { createServer } from "node:http";

const PORT = 59000;
const BUCKET = "/aulora";
const objects = new Map();

function listing(prefix) {
  const each = [...objects].filter(([key]) => key.startsWith(prefix));
  const rows = each.map(
    ([key, bytes]) => `<Contents><Key>${key}</Key><Size>${bytes.length}</Size></Contents>`,
  );
  return (
    '<?xml version="1.0" encoding="UTF-8"?>' +
    '<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">' +
    `<IsTruncated>false</IsTruncated>${rows.join("")}</ListBucketResult>`
  );
}

/** The part of an object that was asked for, or all of it. */
function ranged(bytes, range) {
  const asked = /^bytes=(\d+)-(\d+)$/.exec(range ?? "");
  if (!asked) return [200, bytes];
  const [from, last] = asked.slice(1).map(Number);
  return from >= bytes.length ? [416] : [206, bytes.subarray(from, last + 1)];
}

async function answer(request) {
  const at = new URL(request.url, `http://127.0.0.1:${PORT}`);
  const path = decodeURIComponent(at.pathname);
  if (path !== BUCKET && !path.startsWith(`${BUCKET}/`)) return [404];
  if (!at.searchParams.has("X-Amz-Signature")) return [403];
  const key = path.slice(BUCKET.length + 1);
  const parts = [];
  for await (const part of request) parts.push(part);
  if (request.method === "PUT") {
    if (request.headers["if-none-match"] === "*" && objects.has(key)) return [412];
    objects.set(key, Buffer.concat(parts));
    return [200];
  }
  if (request.method === "DELETE") {
    objects.delete(key);
    return [204];
  }
  if (request.method !== "GET") return [405];
  if (key === "") return [200, listing(at.searchParams.get("prefix") ?? "")];
  const bytes = objects.get(key);
  return bytes ? ranged(bytes, request.headers.range) : [404];
}

const server = createServer(async (request, response) => {
  const [status, body] = await answer(request).catch((why) => [500, why.message]);
  response.writeHead(status).end(body);
});
server.listen(PORT, "127.0.0.1", () => console.log("bucket.mjs listens"));
