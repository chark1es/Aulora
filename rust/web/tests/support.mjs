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
  /^Fetch API cannot load https:\/\/localhost:38443\/(v2\/[\w./-]+|assets\/[\w.-]+\.(wasm|js)) due to access control checks\.$/;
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
 * Collects crashes of the client in this browser: errors that nobody caught,
 * promises that nobody waited for, and what the client itself says when its code
 * has stopped. The page still looks alive after one, so other checks can pass.
 */
export function watch(context, crashes) {
  context.on("weberror", (error) => {
    const own = error.error();
    if (!isCutOff(own, context)) crashes.push(said(own));
  });
  context.on("console", (line) => {
    if (line.text().startsWith("Aulora stopped at")) crashes.push(line.text());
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
