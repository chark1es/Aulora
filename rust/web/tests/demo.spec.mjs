// The shell around small features: gate, session, addresses, views that stay
// alive, live data, drafts and notices.
import { expect, phone, pusher, start, test } from "./support.mjs";

const heading = (page) =>
  page.locator("[data-view]:not([inert])").getByRole("heading", { level: 1 });
const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const rows = (page) => page.getByRole("list", { name: "Messages" }).getByRole("listitem");
const composer = (page) => page.getByRole("textbox", { name: "Message #field-guide" });

/** Opens an address with a session that already exists. */
async function enter(page, server, path = "/") {
  await server("sign-in");
  await start(page, path);
  await expect(heading(page)).toBeVisible();
}

test("a 1.x server is named, and an upgrade is noticed", async ({ page, server }) => {
  await server("server", { kind: "old" });
  await start(page);
  await expect(page.getByRole("status").first()).toHaveText(
    "This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.",
  );
  await server("server", { kind: "modern" });
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
});

test("a page that starts without its server says so, and goes on by itself", async ({ page, context, server }) => {
  test.setTimeout(90_000);
  await server("sign-in");
  const unanswered = (route) => route.abort();
  await context.route(/\/\.well-known\//, unanswered);
  await page.goto("/chat");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Can't reach the server");
  await expect(page.getByRole("status").first()).toHaveText("Check your connection. Aulora keeps trying.");
  // Nothing of the account is there.
  await expect(page.locator("[data-view]")).toHaveCount(0);
  await context.unroute(/\/\.well-known\//, unanswered);
  // It looks every half minute, without a click.
  await expect(rows(page)).not.toHaveCount(0, { timeout: 45_000 });
  // Now a proxy answers in place of its server, as during an update. By now there is a service
  // worker too, and in WebKit what goes through one can't be stopped as above.
  await server("outage", { on: true });
  await page.reload();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Can't reach the server");
  await expect(page.locator("[data-view]")).toHaveCount(0);
  await server("outage", { on: false });
  // At once when the browser says that the network is back.
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await expect(rows(page)).not.toHaveCount(0, { timeout: 10_000 });
});

test("an old client is told to reload", async ({ page, server }) => {
  await server("server", { minimum: "9.0.0" });
  await start(page);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Update needed");
  await expect(page.getByRole("button", { name: "Reload" })).toBeVisible();
});

test("a page that is open while its server becomes too new for it says so, and goes on", async ({
  page,
  server,
}) => {
  await enter(page, server, "/chat");
  await composer(page).fill("half a thought");
  await server("server", { minimum: "9.0.0" });
  await server("drop");
  await expect(page.getByText(/^The server needs a newer version of Aulora than this page/)).toBeVisible({
    timeout: 30_000,
  });
  await expect(composer(page)).toHaveValue("half a thought");
  await server("server", { minimum: "2.0.0" });
  await server("drop");
  await expect(page.getByText(/^The server needs a newer version/)).toHaveCount(0, { timeout: 30_000 });
});

test("signs in by keyboard, and an ended session closes everything", async ({ page, server }) => {
  await start(page, "/chat");
  const name = page.getByRole("textbox", { name: "Name" });
  await name.fill("nobody");
  await name.press("Enter");
  await expect(name).toHaveAccessibleDescription("That name can't sign in.");
  await name.fill("eli");
  await name.press("Enter");
  // It leads to where the address pointed.
  await expect(heading(page)).toHaveText("#field-guide");
  await expect(rows(page).last()).toContainText("Mira Solen");
  await server("sign-out");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
  await expect(page.locator("[data-view]")).toHaveCount(0);
});

test("the rail shows what this server offers and says what waits", async ({ page, server }) => {
  await enter(page, server);
  await expect(rail(page).getByRole("link")).toHaveText([/Chat/, /Notes/]);
  await expect(rail(page).getByRole("link", { name: "Notes, new activity" })).toBeVisible();
  await rail(page).getByRole("link", { name: /Chat/ }).click();
  await expect(rail(page).getByRole("link", { name: /Chat/ })).toHaveAttribute(
    "aria-current",
    "page",
  );
});

test("addresses lead to views, titles and focus", async ({ page, server }) => {
  await enter(page, server);
  await rail(page).getByRole("link", { name: /Notes/ }).click();
  await expect(page).toHaveURL(/\/notes$/);
  await expect(heading(page)).toBeFocused();
  await expect(page).toHaveTitle("Notes · Aulora");
  await page.getByRole("link", { name: "Pad 2" }).click();
  await expect(heading(page)).toHaveText("Pad n2");
  await page.goBack();
  await expect(heading(page)).toHaveText("Notes");
  await page.goForward();
  await expect(heading(page)).toHaveText("Pad n2");
  for (const [path, title] of [
    ["/board/b1", "Not here yet"],
    ["/calendar", "Switched off"],
    ["/nowhere", "Page not found"],
  ]) {
    await page.goto(path);
    await expect(heading(page)).toHaveText(title);
  }
});

test("views keep their text and place, and unsaved text holds its own view and the page", async ({
  page,
  server,
}) => {
  await enter(page, server, "/chat");
  await expect(rows(page).last()).toBeInViewport();
  await rows(page).last().focus();
  for (let i = 0; i < 25; i++) await page.keyboard.press("ArrowUp");
  // The first snapshot has the rows 0 to 99.
  const place = page.locator('[data-row="74"]');
  await expect(place).toBeFocused();
  // The list settles a moment after it last moved.
  await page.waitForTimeout(400);
  const before = await place.boundingBox();

  await rail(page).getByRole("link", { name: /Notes/ }).click();
  await page.getByRole("link", { name: "Pad 1" }).click();
  await page.getByRole("textbox", { name: "Text" }).fill("unsaved");
  const pad = async (n) => {
    await rail(page).getByRole("link", { name: /Notes/ }).click();
    await page.getByRole("link", { name: `Pad ${n}` }).click();
    await expect(heading(page)).toHaveText(`Pad n${n}`);
  };
  await pad(2);
  await pad(3);
  // As many as are kept, and the first of them is as it was.
  await expect(page.locator("[data-view]")).toHaveCount(5);
  await rail(page).getByRole("link", { name: /Chat/ }).click();
  await expect(place).toBeInViewport();
  const after = await place.boundingBox();
  expect(Math.abs(after.y - before.y)).toBeLessThan(2);

  // With more, the oldest go, also this one. Only the view with the unsaved text stays.
  for (const n of [2, 3, 4, 5, 6]) await pad(n);
  await expect(page.locator("[data-view]")).toHaveCount(5);
  await expect(place).toHaveCount(0);
  await pad(1);
  const text = page.locator("[data-view]:not([inert])").getByRole("textbox", { name: "Text" });
  await expect(text).toHaveValue("unsaved");
  // A channel that is opened anew begins at its newest message.
  await rail(page).getByRole("link", { name: /Chat/ }).click();
  await expect(rows(page).last()).toBeInViewport();
  // Hidden views are out of reach.
  await expect(page.getByRole("textbox")).toHaveCount(1);

  const asked = page.waitForEvent("dialog");
  const closing = page.close({ runBeforeUnload: true });
  const dialog = await asked;
  expect(dialog.type()).toBe("beforeunload");
  await dialog.accept();
  await closing;
});

test("live messages arrive, are spoken and follow the end", async ({ page, server }) => {
  await enter(page, server, "/chat");
  await expect(rows(page)).not.toHaveCount(0);
  await server("post", { body: "The trail is open" });
  await expect(rows(page).last()).toContainText("The trail is open");
  await expect(rows(page).last()).toBeInViewport({ ratio: 0.99 });
  await expect(page.getByText("Theo Park: The trail is open")).toHaveCount(1);
  await composer(page).fill("On my way");
  await composer(page).press("Enter");
  await expect(rows(page).last()).toContainText("On my way");
  await expect(composer(page)).toHaveValue("");
});

test("a list whose box shrinks after it was measured is at its end again", async ({
  page,
  server,
  browserName,
}) => {
  test.skip(browserName !== "webkit", "It is about what WebKit says then, see `sizes` in support.mjs.");
  await enter(page, server, "/chat");
  await expect(rows(page).last()).toBeInViewport({ ratio: 0.99 });
  // As the question about a file did it: after the list has heard its height, and in the same frame.
  const late = await page.evaluate(async () => {
    const box = document.querySelector("[data-view]:not([inert]) .timeline");
    const height = box.getBoundingClientRect().height;
    const frame = () => new Promise((done) => requestAnimationFrame(done));
    let count = 0;
    window.addEventListener("error", ({ message }) => {
      if (message.includes("undelivered notifications")) count += 1;
    });
    let shrinks = false;
    // It is told after the list's own observer, which is older.
    const observer = new ResizeObserver(() => {
      if (shrinks) box.style.height = `${Math.round(height * 0.5)}px`;
      shrinks = false;
    });
    observer.observe(box);
    await frame();
    await frame();
    shrinks = true;
    box.style.height = `${Math.round(height * 0.9)}px`;
    for (let left = 4; left; left -= 1) await frame();
    observer.disconnect();
    return count;
  });
  // Otherwise this test is about nothing.
  expect(late).toBeGreaterThan(0);
  await expect(rows(page).last()).toBeInViewport({ ratio: 0.99 });
});

test("older messages load above without moving what is read", async ({ page, server }) => {
  await enter(page, server, "/chat");
  await expect(rows(page).last()).toHaveAttribute("aria-setsize", "100");
  await rows(page).last().focus();
  // To the first loaded message, which asks for the page before it.
  await page.keyboard.press("Home");
  const first = page.locator('[data-row="0"]');
  await expect(first).toBeFocused();
  const text = await first.textContent();
  await expect(first).toHaveAttribute("aria-setsize", /^[2-9]\d\d$/);
  // The same message has the focus, now with others before it.
  await expect(first).toHaveAttribute("aria-posinset", /^[1-9]\d\d$/);
  await expect(first).toBeFocused();
  await expect(first).toBeInViewport();
  expect(await first.textContent()).toBe(text);
  // Loading history says nothing.
  await expect(page.getByText(/^(Mira|Theo|Eli) \w+: /)).toHaveCount(0);
});

test("a draft and the last place survive leaving at once", async ({ page, server }) => {
  await enter(page, server, "/chat");
  await composer(page).fill("half a thought");
  await page.goto("/");
  await expect(heading(page)).toHaveText("#field-guide");
  await expect(composer(page)).toHaveValue("half a thought");
  await expect(page).toHaveURL(/\/chat$/);
});

test("a draft and the last place survive closing the tab at once", async ({
  page,
  server,
  context,
}) => {
  await enter(page, server, "/chat");
  await composer(page).fill("half a thought");
  const closed = page.waitForEvent("close");
  await page.close({ runBeforeUnload: true });
  await closed;
  const next = await context.newPage();
  await start(next, "/");
  await expect(heading(next)).toHaveText("#field-guide");
  await expect(composer(next)).toHaveValue("half a thought");
});

test("opening the start page doesn't forget the place", async ({ page, server }) => {
  await enter(page, server, "/notes/n3");
  await expect(heading(page)).toHaveText("Pad n3");
  // Twice, because the first visit could have replaced it.
  for (let i = 0; i < 2; i++) {
    await page.goto("/");
    await expect(heading(page)).toHaveText("Pad n3");
  }
});

test("a lost connection is said, and mended by itself", async ({ page, server }) => {
  await enter(page, server, "/chat");
  // At the server, because WebKit still opens sockets while it is "offline".
  await server("outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await server("post", { body: "while away" });
  await server("outage", { on: false });
  await expect(rows(page).last()).toContainText("while away");
  await expect(page.getByText(/^Reconnecting/)).toHaveCount(0);
});

test("a message sent into a dead connection arrives once it is mended", async ({
  page,
  server,
  context,
}) => {
  await enter(page, server, "/chat");
  await expect(rows(page)).not.toHaveCount(0);
  await context.setOffline(true);
  await composer(page).fill("written offline");
  await composer(page).press("Enter");
  await context.setOffline(false);
  await expect(rows(page).last()).toContainText("written offline");
  expect((await server("log")).messages).toBe(10_001);
});

test("a busy server ends a stream without costing a draft", async ({ page, server }) => {
  await enter(page, server, "/chat");
  await expect(rows(page)).not.toHaveCount(0);
  await composer(page).fill("half a thought");
  await server("close", { code: "unavailable" });
  // The stream comes back by itself.
  await server("post", { body: "after the trouble" });
  await expect(rows(page).last()).toContainText("after the trouble");
  await page.reload();
  await expect(composer(page)).toHaveValue("half a thought");
  // Losing access is different. Only an open stream can hear of it.
  await expect(rows(page)).not.toHaveCount(0);
  await server("close", { code: "denied" });
  await expect(page.getByText("This conversation is gone.")).toBeVisible();
  // At once, so that the next start has to finish the deletion. The browser
  // must not put the text back into the field either.
  await page.reload();
  await expect(composer(page)).toHaveValue("");
});

test("a second tab says that it can't keep unsent work", async ({ page, server, context }) => {
  await enter(page, server, "/chat");
  await expect(rows(page)).not.toHaveCount(0);
  const other = await context.newPage();
  await start(other, "/chat");
  await expect(other.getByText(/can't keep unsent work/)).toBeVisible();
  await expect(rows(other)).not.toHaveCount(0);
});

test("the theme is chosen once and kept", async ({ page, server }) => {
  await enter(page, server);
  const root = page.locator("html");
  await expect(root).toHaveAttribute("data-theme", "dark");
  const dark = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  await page.getByRole("radio", { name: "Light" }).check();
  await expect(root).toHaveAttribute("data-theme", "light");
  expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).not.toBe(dark);
  await page.goto("/notes");
  await expect(heading(page)).toHaveText("Notes");
  await expect(root).toHaveAttribute("data-theme", "light");
});

test("large text and a narrow page fit", async ({ page, server }) => {
  await enter(page, server, "/chat");
  await page.evaluate(() => document.documentElement.style.setProperty("font-size", "200%"));
  await expect(composer(page)).toBeInViewport({ ratio: 0.5 });
  const fits = await page.evaluate(
    () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
  );
  expect(fits).toBe(true);
  await test.info().attach("shell-200", {
    body: await page.screenshot(),
    contentType: "image/png",
  });
});

for (const theme of ["dark", "light"]) {
  test(`looks right in ${theme}`, async ({ page, server }) => {
    await page.addInitScript((theme) => localStorage.setItem("aulora.theme", theme), theme);
    await enter(page, server, "/chat");
    await expect(rows(page)).not.toHaveCount(0);
    await test.info().attach(`shell-${theme}${phone() ? "-phone" : ""}`, {
      body: await page.screenshot(),
      contentType: "image/png",
    });
  });
}

test("a refused notification is said in the client", async ({
  page,
  server,
  context,
  browserName,
}) => {
  test.skip(browserName !== "chromium", "Only Chromium lets a test deliver a push.");
  const origin = "http://localhost:38300";
  // Without the permission, every browser refuses.
  await context.clearPermissions();
  await server("sign-in");
  await start(page, `${origin}/`);
  const push = await pusher(page, origin);
  await page.goto(`${origin}/call/guest`);
  await push();
  await expect
    .poll(async () => {
      await start(page, `${origin}/`);
      // The worker answers a moment after the page has asked.
      const notice = page.getByText(/refused to show a notification/);
      return notice.waitFor({ timeout: 2_000 }).then(
        () => true,
        () => false,
      );
    })
    .toBe(true);
  await page.getByRole("button", { name: "OK" }).click();
  await page.reload();
  await expect(heading(page)).toBeVisible();
  await expect(page.getByText(/refused to show a notification/)).toHaveCount(0);
});

test("a new release waits for a click", async ({ page, server, browserName }) => {
  test.skip(
    browserName !== "chromium",
    "It needs a worker and a Secure cookie on plain localhost together.",
  );
  const plain = "http://localhost:38300/";
  await server("sign-in");
  await start(page, plain);
  await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true);
  await page.reload();
  await expect(heading(page)).toHaveText("Aulora");
  await expect(page.getByText(/A new version is ready/)).toHaveCount(0);
  await server("release");
  await page.evaluate(async () => (await navigator.serviceWorker.ready).update());
  await expect(page.getByText(/A new version is ready/)).toBeVisible();
  await Promise.all([page.waitForEvent("load"), page.getByRole("button", { name: "Reload" }).click()]);
  await expect(heading(page)).toHaveText("Aulora");
  await expect(page.getByText(/A new version is ready/)).toHaveCount(0);
});

test("a right click opens a menu that the keys go through", async ({ page, server }) => {
  await enter(page, server, "/chat");
  const row = rows(page).last();
  const menu = page.getByRole("menu", { name: "Actions" });
  const item = (name) => menu.getByRole("menuitem", { name });
  await row.click({ button: "right" });
  await expect(menu.getByRole("menuitem")).toHaveText(["Answer", "Forward", "Archive", "Forget"]);
  await expect(item("Answer")).toBeFocused();
  // All of it is on the page, although the row is at the end.
  const { x, y, width, height } = await menu.boundingBox();
  const size = page.viewportSize();
  expect(x >= 0 && y >= 0 && x + width <= size.width && y + height <= size.height).toBe(true);
  for (const [key, name] of [
    ["ArrowUp", "Forget"],
    ["ArrowDown", "Answer"],
    ["f", "Forward"],
    ["f", "Forget"],
    ["Home", "Answer"],
    ["a", "Archive"],
  ]) {
    await page.keyboard.press(key);
    await expect(item(name)).toBeFocused();
  }
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(row).toBeFocused();
  // The key for menus sends the same event, without a pointer.
  await page.keyboard.press("ArrowUp");
  // The focus follows with the next frame.
  await expect(row).not.toBeFocused();
  const other = rows(page).and(page.locator(":focus"));
  await expect(other).toHaveCount(1);
  await other.dispatchEvent("contextmenu");
  await expect(item("Answer")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(page.getByText("Chosen: Forward")).toHaveCount(1);
  await expect(menu).toHaveCount(0);
  await expect(other).toBeFocused();
});

test("a menu goes away with a click elsewhere, and the browser keeps its own", async ({
  page,
  server,
}) => {
  await enter(page, server, "/chat");
  const row = rows(page).last();
  const menu = page.getByRole("menu");
  await row.click({ button: "right" });
  await expect(menu).toBeVisible();
  await composer(page).click();
  await expect(menu).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
  const drawn = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(done)));
  await composer(page).click({ button: "right" });
  await drawn();
  await expect(menu).toHaveCount(0);
  await row.click({ button: "right", modifiers: ["Shift"] });
  await drawn();
  await expect(menu).toHaveCount(0);
  // Someone who selected text wants to copy it.
  await row.locator("p").click({ clickCount: 3 });
  await row.locator("p").click({ button: "right" });
  await drawn();
  await expect(menu).toHaveCount(0);
});
