import { expect, test as base } from "@playwright/test";

export { expect };
export const measure = (name, value) =>
  base.info().annotations.push({ type: `measure:${name}`, description: String(value) });
export const phone = () => base.info().project.name.endsWith("-phone");

/**
 * WebKit writes this line when a page is left while one of its requests is on
 * its way. Playwright takes every such line for an error that nobody caught.
 * This one is caught: `Http` turns it into "no answer", and the loader of the
 * parts into a part that isn't here yet, which 5-parts.spec.mjs tests. A
 * promise that really has nobody begins with "Unhandled Promise Rejection"
 * instead.
 */
const CUT_OFF =
  /^Fetch API cannot load https:\/\/localhost:38443\/(v2\/[\w./-]+|\.well-known\/aulora-v2\.json|assets\/[\w.-]+\.(wasm|js)) due to access control checks\.$/;
// The stack begins with the whole line. WebKit leaves the stack out at times, and what
// Playwright then has is the line cut in two at its first colon, without the next letter.
const isCutOff = (error, context) => {
  const line = error?.stack ? String(error.stack).split("\n")[0] : `${error?.name}:/${error?.message}`;
  return context.browser()?.browserType().name() === "webkit" && CUT_OFF.test(line);
};
/** Never without words, or nobody knows what it was. */
const said = (error) =>
  String(error?.stack || (error instanceof Error ? `${error.name}: ${error.message}` : error));

/**
 * WebKit says this when a size changed while sizes were told, and tells the rest with the next
 * frame. Whether that is a fault depends on whose size it was. So `sizes`, which knows it, decides
 * in place of this line.
 */
const LATE_SIZE = /^(\w*: ?)?ResizeObserver loop completed with undelivered notifications\.$/;
const isLateSize = (error, context) =>
  context.browser()?.browserType().name() === "webkit" && LATE_SIZE.test(said(error).split("\n")[0]);

/**
 * Runs in each page of WebKit, and says whose size changed while sizes were told. `rows.rs`, which
 * has the client's only observer, is written so that it changes none then.
 *
 * One case is no fault: only the height of a list's own box is another one. What is in the box
 * can't change that, and neither can `rows.rs`. It gives way to what stands below it, such as the
 * question about a file, and that can be drawn between the report and the end of its frame. The
 * list hears of it with the next frame and goes to its end again: see "a list whose box shrinks" in
 * demo.spec.mjs. If it doesn't hear of it, this says so.
 */
function sizes() {
  const Native = window.ResizeObserver;
  if (!Native) return;
  const told = new Map();
  const size = (one) => {
    const style = getComputedStyle(one);
    const less = (...sides) => sides.reduce((all, side) => all + parseFloat(style[side]), 0);
    const box = one.getBoundingClientRect();
    const [aside, above] = [less("borderLeftWidth", "borderRightWidth"), less("borderTopWidth", "borderBottomWidth")];
    // The observer leaves the scrollbars out.
    const bar = (whole, inner) => Math.max(0, Math.round(whole - inner));
    return [
      box.width - less("paddingLeft", "paddingRight") - aside - bar(one.offsetWidth - aside, one.clientWidth),
      box.height - less("paddingTop", "paddingBottom") - above - bar(one.offsetHeight - above, one.clientHeight),
    ];
  };
  window.ResizeObserver = class extends Native {
    constructor(callback) {
      super((entries, observer) => {
        for (const { target, contentRect } of entries) told.set(target, [contentRect.width, contentRect.height]);
        return callback(entries, observer);
      });
    }
    observe(target, options) {
      if (!told.has(target)) told.set(target, [0, 0]);
      super.observe(target, options);
    }
    unobserve(target) {
      told.delete(target);
      super.unobserve(target);
    }
  };
  window.addEventListener("error", ({ message }) => {
    if (!message?.includes("ResizeObserver")) return;
    const round = (sides) => sides.map((side) => Math.round(side * 100) / 100).join("×");
    const differs = (one, other) => Math.abs(one - other) > 0.01;
    const isUntold = ([one, before]) =>
      one.isConnected && told.get(one) === before && size(one).some((side, at) => differs(side, before[at]));
    const changed = [...told].filter(isUntold).map(([one, before]) => [one, before, size(one)]);
    const say = (which, more = "") => {
      const names = which.map(
        ([one, before, now]) => `<${one.localName} class="${one.className}"> ${round(before)} to ${round(now)}`,
      );
      const all = names.join(", ") || "none that is observed";
      console.error(`Sizes: ${all}, of ${told.size}, at ${location.pathname}${more}`);
    };
    const isBox = ([one, before, now]) => one.matches("div.timeline") && !differs(before[0], now[0]);
    if (!changed.length || !changed.every(isBox)) return say(changed);
    // Each report brings a list of its own, so the old one still being there means that none came.
    let frames = 3;
    const look = () => {
      frames -= 1;
      if (frames) return requestAnimationFrame(look);
      const missed = changed.filter(isUntold);
      if (missed.length) say(missed, ", and nobody told it");
    };
    requestAnimationFrame(look);
  });
}

/**
 * Collects crashes of the client in this browser: errors that nobody caught,
 * promises that nobody waited for, and what the client itself says when its code
 * has stopped. The page still looks alive after one, so other checks can pass.
 */
export function watch(context, crashes) {
  if (context.browser()?.browserType().name() === "webkit") {
    context.addInitScript(sizes).catch(() => {});
  }
  context.on("weberror", (error) => {
    const own = error.error();
    if (!isCutOff(own, context) && !isLateSize(own, context)) crashes.push(said(own));
  });
  context.on("console", (line) => {
    if (/^(Aulora stopped at|Sizes: )/.test(line.text())) crashes.push(line.text());
  });
}

export const test = base.extend({
  /** No test passes with a crash. */
  crashes: [
    async ({ context }, use) => {
      const crashes = [];
      watch(context, crashes);
      await use(crashes);
      expect(crashes).toEqual([]);
    },
    { auto: true },
  ],
  /** Changes the fake server: `await server("sign-in")`. */
  server: async ({ page, baseURL }, use) => {
    const server = async (name, body = {}) => {
      const response = await page.request.post(new URL(`/test/${name}`, baseURL).href, {
        data: body,
      });
      expect(response.ok()).toBe(true);
      const text = await response.text();
      return text === "ok" ? null : JSON.parse(text);
    };
    await server("reset");
    await use(server);
  },
  /** Calls the harness's Rust functions in the page. */
  rust: async ({ page }, use) => {
    await use((name, ...args) =>
      page.evaluate(
        async ({ name, args }) => {
          const link = document.querySelector('link[rel="modulepreload"]');
          const module = await import(link.href);
          const result = await module[name](...args);
          try {
            return JSON.parse(result);
          } catch {
            return result ?? null;
          }
        },
        { name, args },
      ),
    );
  },
});

/** Loads the client and waits until its Wasm runs. */
export async function start(page, path = "/") {
  await page.goto(path);
  await expect(page.locator("#starting")).toHaveCount(0, { timeout: 30_000 });
}

/** Returns a function that delivers a push to this origin's worker. */
export async function pusher(page, origin) {
  const session = await page.context().newCDPSession(page);
  const registrations = [];
  session.on("ServiceWorker.workerRegistrationUpdated", (event) =>
    registrations.push(...event.registrations),
  );
  await session.send("ServiceWorker.enable");
  await page.evaluate(() => navigator.serviceWorker.ready);
  await expect.poll(() => registrations.length).toBeGreaterThan(0);
  return () =>
    session.send("ServiceWorker.deliverPushMessage", {
      origin,
      registrationId: registrations.at(-1).registrationId,
      data: JSON.stringify({ title: "Mira", body: "private words" }),
    });
}
