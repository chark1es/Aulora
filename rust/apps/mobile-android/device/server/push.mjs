// Stands in for the push server of an app such as ntfy, which wakes the app on phones without
// Google's services: it keeps the last thing that somebody posts to an address, until a check
// asks for it there. checks/push.rs has the same port, and only this machine can reach it.
import { createServer } from "node:http";

const PORT = 38446;
const pushes = new Map();

createServer(async (request, response) => {
  if (request.method === "POST") {
    const parts = [];
    for await (const part of request) parts.push(part);
    pushes.set(request.url, Buffer.concat(parts));
    response.writeHead(201).end();
    return;
  }
  const push = pushes.get(request.url);
  response.writeHead(push ? 200 : 404).end(push);
}).listen(PORT, "127.0.0.1", () => console.log("push.mjs listens"));
