// Aulora's service worker: offline start, updates and content-free wakes.
// It never sees messages, tokens or another page's requests.
const VERSION = "__VERSION__";
const CACHE = `aulora-${VERSION}`;
const ASSETS = __ASSETS__;
// Outlives a release. It holds only the name of an error.
const NOTES = "aulora-notes";
const UNSHOWN = "/unshown-notification";

self.addEventListener("install", (event) => {
  // Waits for the page's `take-over`, so that an open client keeps its files.
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll([...ASSETS, "/"])));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(names.filter((name) => name !== CACHE && name !== NOTES).map((name) => caches.delete(name)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("message", (event) => {
  if (event.data?.type === "take-over") self.skipWaiting();
  // A page of the client asks whether anything failed while it was away.
  if (event.data?.type === "any-unshown") event.waitUntil(tellUnshown([event.source]));
  if (event.data?.type === "unshown-seen") event.waitUntil(caches.delete(NOTES));
});

async function tellUnshown(pages) {
  const note = await caches.match(UNSHOWN, { cacheName: NOTES });
  if (!note) return;
  const reason = await note.text();
  for (const page of pages) page.postMessage({ type: "unshown", reason });
}

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== self.location.origin) return;
  if (ASSETS.includes(url.pathname)) {
    event.respondWith(
      caches.match(url.pathname, { cacheName: CACHE }).then((found) => found ?? fetch(request)),
    );
    return;
  }
  // The guest page isn't this client. Neither is anything with a file name, nor where other
  // services send people back to: the server answers there, or nobody.
  const ours = request.mode === "navigate" && !/^\/(call\/guest|v2|\.well-known|api|oauth)(\/|$)/.test(url.pathname);
  if (!ours || url.pathname.split("/").pop().includes(".")) return;
  // The network first, so that a new release shows up at once.
  event.respondWith(
    fetch(request).catch(async () => (await caches.match("/", { cacheName: CACHE })) ?? Response.error()),
  );
});

self.addEventListener("push", (event) => {
  // Whatever arrived with the push is ignored, on purpose: the notification
  // says nothing about who wrote or what.
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const own = pages.filter((page) => !new URL(page.url).pathname.startsWith("/call/guest"));
      for (const page of own) page.postMessage({ type: "wake" });
      if (own.some((page) => page.focused)) return;
      try {
        await self.registration.showNotification("Aulora", {
          body: "New activity",
          icon: "/icon.svg",
          tag: "aulora-activity",
        });
        await caches.delete(NOTES);
      } catch (error) {
        // Nobody sees a worker's errors, so the client says it when it can.
        console.error("Aulora couldn't show a notification:", error.name, error.message);
        const notes = await caches.open(NOTES);
        await notes.put(UNSHOWN, new Response(`${error.name}: ${error.message}`));
        await tellUnshown(own);
      }
    })(),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const page = pages.find((page) => !new URL(page.url).pathname.startsWith("/call/guest"));
      if (page) await page.focus();
      else await self.clients.openWindow("/");
    })(),
  );
});
