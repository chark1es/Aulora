// Aulora's service worker: offline start, updates and content-free wakes.
// It never sees messages, tokens or another page's requests.
const VERSION = "__VERSION__";
const CACHE = `aulora-${VERSION}`;
const ASSETS = __ASSETS__;
// Outlives a release. It holds only the name of an error.
const NOTES = "aulora-notes";
const UNSHOWN = "/unshown-notification";
// When this device wants no sound, as the page worked it out. It holds only times.
const QUIET = "aulora-quiet";
const TIMES = "/quiet-times";
// How long a page has to decide, and the server to answer.
const PATIENCE = 5000;

self.addEventListener("install", (event) => {
  // Waits for the page's `take-over`, so that an open client keeps its files.
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll([...ASSETS, "/"])));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(names.filter((name) => ![CACHE, NOTES, QUIET].includes(name)).map((name) => caches.delete(name)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("message", (event) => {
  if (event.data?.type === "take-over") self.skipWaiting();
  // A page of the client asks whether anything failed while it was away.
  if (event.data?.type === "any-unshown") event.waitUntil(tellUnshown([event.source]));
  if (event.data?.type === "unshown-seen") event.waitUntil(caches.delete(NOTES));
  if (event.data?.type === "quiet") {
    const times = new Response(JSON.stringify(event.data.times));
    event.waitUntil(caches.open(QUIET).then((cache) => cache.put(TIMES, times)));
  }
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

const wait = (time) => new Promise((done) => setTimeout(done, time));

/** What the newest wake of this device was about: its kind and IDs, never words. `null` if
 * that is over, `undefined` if nobody answers. The answer is kept nowhere. */
async function newest() {
  try {
    const answer = await fetch("/v2/query/notifications.wake", {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      redirect: "error",
      headers: { "content-type": "application/json" },
      body: '{"wake":null}',
      signal: AbortSignal.timeout(PATIENCE),
    });
    return answer.ok ? await answer.json() : undefined;
  } catch {
    return undefined;
  }
}

/** Wakes the open pages. One of them can know what may be shown, and then shows it itself.
 * Says `shown` or `nothing`, and nothing at all if no page decides in time. */
function decided(pages) {
  const answers = pages.map(
    (page) =>
      new Promise((done) => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = ({ data }) => done(data);
        page.postMessage({ type: "wake" }, [port2]);
      }),
  );
  return Promise.race([...answers, wait(PATIENCE)]);
}

async function isQuiet(ring) {
  const found = await caches.match(TIMES, { cacheName: QUIET });
  if (!found) return false;
  const { calls, times } = await found.json();
  const now = Date.now();
  return !(ring && calls) && times.some(([from, until]) => from <= now && now < until);
}

self.addEventListener("push", (event) => {
  // Whatever arrived with the push is ignored, on purpose: the notification
  // says nothing about who wrote or what.
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const own = pages.filter((page) => !new URL(page.url).pathname.startsWith("/call/guest"));
      const answer = decided(own);
      if (own.some((page) => page.focused)) return;
      const outcome = own.length ? await answer : undefined;
      if (outcome === "shown") return;
      // Safari takes the permission away from a worker that shows nothing, and the others
      // allow it now and then.
      const insists = /AppleWebKit/.test(navigator.userAgent) && !/Chrome/.test(navigator.userAgent);
      const there = await self.registration.getNotifications();
      if (outcome === "nothing" && (there.length || !insists)) return;
      const woken = outcome === "nothing" ? null : await newest();
      const ring = woken?.kind === "ring";
      try {
        await self.registration.showNotification("Aulora", {
          body: ring ? "Someone is calling you." : "Something new is waiting for you.",
          icon: "/icon.svg",
          tag: "aulora-activity",
          silent: outcome === "nothing" || (await isQuiet(ring)),
          data: { open: woken ? `wake=${woken.wake}` : null },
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
  // `open` names what it was about, and only a page can find the place. `path` is there if a
  // page has shown it, for the time when that page is gone.
  const { open, path } = event.notification.data ?? {};
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const page = pages.find((page) => !new URL(page.url).pathname.startsWith("/call/guest"));
      if (page) {
        if (open) page.postMessage({ type: "open", open });
        await page.focus();
      } else {
        await self.clients.openWindow(path ?? (open ? `/#${open}` : "/"));
      }
    })(),
  );
});
