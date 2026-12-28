// How long it takes until the messages of a channel are there. Most people open Aulora in
// one. The page takes the time itself, to the frame: the tests only look now and then.
import { watch } from "../support.mjs";
import { expect, heading, measure, stage, test, view } from "./people.mjs";

/** The middle one of these counts, because a machine of the tests is sometimes busy. */
const RUNS = 5;
/** One way to the server and back, as on a phone. */
const FAR = 80;
const LAST = "The last of forty";

/** Runs in the page: from its beginning, or from a click, until the last message is drawn. */
function stopwatch(wanted) {
  let begun = 0;
  window.shown = null;
  addEventListener("click", () => (begun = performance.now()), true);
  const look = () => {
    const rows = document.querySelectorAll("[data-view]:not([inert]) [data-row]");
    if ([...rows].some((one) => one.textContent.includes(wanted))) {
      window.shown = performance.now() - begun;
    } else requestAnimationFrame(look);
  };
  look();
}

for (const [name, ms] of [
  ["near", 0],
  ["far", FAR],
]) {
  test(`a channel opens quickly, with a server that is ${name}`, async ({
    owner,
    newChannel,
    browser,
    contextOptions,
    crashes,
  }) => {
    test.setTimeout(240_000);
    const id = await newChannel(`open-${name}`);
    for (let n = 1; n < 40; n++) await owner.say(id, `Message ${n}`);
    await owner.say(id, LAST);
    const { cookies } = await owner.context.storageState();
    const times = { first: [], start: [], again: [] };
    const shown = async (page) => {
      await expect.poll(() => page.evaluate(() => window.shown)).not.toBeNull();
      return page.evaluate(() => window.shown);
    };
    await stage(owner.context, "slow", { ms });
    for (let run = 0; run < RUNS; run++) {
      // Signed in, and nothing else is known in this browser: the first visit.
      const context = await browser.newContext({
        ...contextOptions,
        storageState: { cookies, origins: [] },
      });
      watch(context, crashes);
      await context.addInitScript(stopwatch, LAST);
      const page = await context.newPage();
      await page.goto(`/chat/${id}`);
      times.first.push(await shown(page));
      // From now on the browser has the files itself.
      await page.evaluate(() => navigator.serviceWorker.ready.then(() => null));
      await page.close();

      const again = await context.newPage();
      await again.goto(`/chat/${id}`);
      times.again.push(await shown(again));
      await context.close();

      // From the start page of a first visit, as soon as the channel can be chosen.
      const other = await browser.newContext({
        ...contextOptions,
        storageState: { cookies, origins: [] },
      });
      watch(other, crashes);
      await other.addInitScript(stopwatch, LAST);
      const start = await other.newPage();
      await start.goto("/chat");
      await expect(heading(start)).toHaveText("Chat");
      await start.locator(`a[href="/chat/${id}"]:visible`).first().click();
      times.start.push(await shown(start));
      await expect(view(start).getByRole("list", { name: "Messages" })).toBeVisible();
      await other.close();
    }
    for (const [what, all] of Object.entries(times)) {
      const sorted = all.map(Math.round).sort((a, b) => a - b);
      measure(`channel-${what}-${name}-ms`, `${sorted[RUNS >> 1]} (${sorted.join(", ")})`);
    }
  });
}
