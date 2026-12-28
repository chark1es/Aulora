// What a build costs in time, for comparing two of them on one machine. It
// fails only if the client doesn't work: a shared machine is no clock.
// See speed.sh.
import { appendFileSync } from "node:fs";
import { expect, start, test } from "./support.mjs";

const rows = (page) => page.getByRole("list", { name: "Messages" }).getByRole("listitem");
const middle = (values) => values.sort((a, b) => a - b)[Math.floor(values.length / 2)];

test("start, scroll, change views and type", async ({ browser, baseURL, page: first, server }) => {
  test.setTimeout(240_000);
  await server("sign-in");
  const cookies = await first.context().cookies();
  const say = (what, value) =>
    appendFileSync(
      "../results/speed.md",
      `| ${process.env.CLIENT} | ${process.env.ROUND} | ${what} | ${value.toFixed(1)} |\n`,
    );

  /** A new browser profile on a machine that is four times slower. */
  const open = async () => {
    const context = await browser.newContext({ baseURL, ignoreHTTPSErrors: true });
    await context.addCookies(cookies);
    const page = await context.newPage();
    const session = await context.newCDPSession(page);
    await session.send("Emulation.setCPUThrottlingRate", { rate: 4 });
    await session.send("Performance.enable");
    /** Milliseconds of work for something, without the waiting. */
    const work = async (act) => {
      const busy = async () => {
        const { metrics } = await session.send("Performance.getMetrics");
        return metrics.find((one) => one.name === "TaskDuration").value * 1000;
      };
      const before = await busy();
      await act();
      return (await busy()) - before;
    };
    return { context, page, work };
  };

  // The browser compiles Wasm beside its main thread, which only the clock sees.
  const [starts, waits] = [[], []];
  for (let n = 0; n < 7; n++) {
    const { context, page, work } = await open();
    const began = Date.now();
    starts.push(
      await work(async () => {
        await start(page, "/chat");
        await expect(rows(page).last()).toBeVisible();
      }),
    );
    waits.push(Date.now() - began);
    await context.close();
  }
  say("start, ms of work", middle(starts));
  say("start, ms by the clock", middle(waits));

  const { context, page, work } = await open();
  await start(page, "/chat");
  await expect(rows(page).last()).toBeVisible();
  const list = await page.locator(".timeline").boundingBox();
  await page.mouse.move(list.x + list.width / 2, list.y + list.height / 2);
  const scrolls = [];
  for (let n = 0; n < 5; n++) {
    scrolls.push(
      await work(async () => {
        for (let turn = 0; turn < 60; turn++) {
          await page.mouse.wheel(0, -240);
          await page.waitForTimeout(16);
        }
      }),
    );
  }
  say("scrolling 14,400 pixels, ms of work", middle(scrolls));

  const rail = page.getByRole("navigation", { name: "Aulora" });
  const title = page.locator("[data-view]:not([inert])").getByRole("heading", { level: 1 });
  const changes = [];
  for (let n = 0; n < 9; n++) {
    changes.push(
      await work(async () => {
        await rail.getByRole("link", { name: /Notes/ }).click();
        await expect(title).toHaveText("Notes");
        await rail.getByRole("link", { name: /Chat/ }).click();
        await expect(title).toHaveText("#field-guide");
      }),
    );
  }
  say("two changes of view, ms of work", middle(changes));

  const field = page.getByRole("textbox", { name: "Message #field-guide" });
  await field.click();
  say("typing 100 letters, ms of work", await work(() => field.pressSequentially("a".repeat(100))));
  await context.close();
});
