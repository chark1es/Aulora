// What the web client has to keep doing in every browser: the accessibility
// tree, keyboard use, composition, copying, text size and long lists.
import { expect, test } from "@playwright/test";

const MESSAGES = 10_000;
const phone = (info) => info.project.name.endsWith("-phone");
const measure = (name, value) =>
  test.info().annotations.push({ type: `measure:${name}`, description: String(value) });

const probe = (page) => page.evaluate(() => JSON.parse(window.auloraProbe?.() || "null"));
const settled = (page) =>
  page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );

async function open(page, hash = "", theme = "dark") {
  const problems = [];
  page.on("pageerror", (error) => problems.push(`${error}`));
  page.on("console", (line) => line.type() === "error" && problems.push(line.text()));
  await page.goto(`?theme=${theme}${hash}`);
  await expect
    .poll(() => probe(page), {
      message: `starts, but: ${problems.join(" | ").slice(0, 600)}`,
      timeout: 30_000,
    })
    .not.toBeNull();
  await settled(page);
  return problems;
}

test("runs under the strict policy in both themes", async ({ page, browserName }) => {
  for (const theme of ["dark", "light"]) {
    for (const hash of ["", "#chat", "#document"]) {
      const problems = await open(page, hash, theme);
      expect((await probe(page)).scheme.toLowerCase()).toBe(theme);
      // Before the screenshot: in WebKit, Playwright adds a <style> element
      // for each one, and the policy rightly refuses it.
      expect(problems).toEqual([]);
      page.removeAllListeners("console");
      await test.info().attach(`${browserName}-${theme}${hash.replace("#", "-")}`, {
        body: await page.screenshot(),
        contentType: "image/png",
      });
      await page.goto("about:blank");
    }
  }
});

test("the newest message is whole on screen, whatever changes its height", async ({ page }) => {
  const problems = await open(page, "#chat");
  const last = page.getByRole("list", { name: "Messages" }).getByRole("listitem").last();
  const whole = async () => {
    await expect(last).toHaveAttribute("aria-posinset", `${(await probe(page)).messages}`);
    await expect(last).toBeInViewport({ ratio: 0.99 });
  };
  await page.evaluate(() => document.fonts.ready);
  await whole();
  // A phone's keyboard takes about this much.
  const size = page.viewportSize();
  await page.setViewportSize({ width: size.width, height: Math.round(size.height * 0.6) });
  await whole();
  await page.setViewportSize({ width: Math.round(size.width * 0.8), height: size.height });
  await whole();
  await page.keyboard.type("One\u00a0more ".repeat(30));
  await page.keyboard.press("Enter");
  await whole();
  // A resize loop is reported here. It means that rows can jump.
  expect(problems).toEqual([]);
});

test("tree: sign-in names, states and errors", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("heading", { level: 1, name: "Sign in to Aulora" })).toBeVisible();
  const password = page.getByLabel("Password");
  await page.getByRole("textbox", { name: "Email" }).fill("eli@example.test");
  await password.fill("wrong");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(password).toHaveAttribute("aria-invalid", "true");
  await expect(password).toHaveAccessibleDescription(/don't match/);
  await expect(password).toBeFocused();
});

test("tree: channels, messages, composer and live region", async ({ page, browserName }) => {
  await open(page, "#chat");
  const channels = page.getByRole("navigation", { name: "Channels" });
  await expect(channels.getByRole("link")).toHaveCount(10);
  await expect(channels.getByRole("link", { name: "#design-review" })).toHaveAttribute(
    "aria-current",
    "page",
  );
  const rows = page.getByRole("list", { name: "Messages" }).getByRole("listitem");
  await expect(rows.last()).toHaveAttribute("aria-posinset", `${MESSAGES}`);
  await expect(rows.last()).toHaveAttribute("aria-setsize", `${MESSAGES}`);
  await channels.getByRole("link", { name: "#general" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "#general" })).toBeVisible();
  const composer = page.getByRole("textbox", { name: "Message #general" });
  await composer.fill("The map is ready");
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.getByRole("status")).toHaveText("Eli Rowan: The map is ready");
  await expect(rows.last()).toContainText("The map is ready");
  if (browserName === "chromium") {
    const session = await page.context().newCDPSession(page);
    const { nodes } = await session.send("Accessibility.getFullAXTree");
    const roles = nodes.filter((n) => !n.ignored).map((n) => n.role?.value);
    measure("axNodes", roles.length);
    expect(roles.filter((r) => r === "listitem").length).toBeGreaterThan(10);
  }
});

test("tree: the document's outline", async ({ page }) => {
  await open(page, "#document");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Ridgeline field guide");
  await expect(page.getByRole("heading", { level: 2 })).toHaveCount(60);
});

test("tree: focus order", async ({ page, browserName }) => {
  await open(page, "#chat");
  // Safari's Tab skips links unless Option is held or a setting is on.
  const tab = browserName === "webkit" ? "Alt+Tab" : "Tab";
  const links = page.getByRole("navigation").getByRole("link");
  await links.first().focus();
  for (let i = 1; i < 10; i++) {
    await page.keyboard.press(tab);
    await expect(links.nth(i)).toBeFocused();
  }
  await page.keyboard.press(tab);
  await expect(page.getByRole("listitem").and(page.locator(":focus"))).toHaveCount(1);
  await page.keyboard.press(tab);
  await expect(page.getByRole("textbox", { name: "Message #design-review" })).toBeFocused();
  await page.keyboard.press(tab);
  await expect(page.getByRole("button", { name: "Send" })).toBeFocused();
});

test("tree: rows by keyboard, across the whole history", async ({ page }) => {
  const problems = await open(page, "#chat");
  const row = (n) => page.locator(`[aria-posinset="${n}"]`);
  await row(MESSAGES).focus();
  await page.keyboard.press("ArrowUp");
  await expect(row(MESSAGES - 1)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(row(1)).toBeFocused();
  await expect(row(1)).toBeInViewport({ ratio: 0.99 });
  await page.keyboard.press("ArrowDown");
  await expect(row(2)).toBeFocused();
  await page.keyboard.press("End");
  await expect(row(MESSAGES)).toBeFocused();
  await expect(row(MESSAGES)).toBeInViewport({ ratio: 0.99 });
  expect(problems).toEqual([]);
});

test("quick keys all count, and focus is never nowhere", async ({ page }) => {
  await open(page, "#chat");
  const row = (n) => page.locator(`[aria-posinset="${n}"]`);
  // Without a frame in between, as when a key is held on a slow machine.
  // Returns whether a row had the focus after every key.
  const press = (keys) =>
    page.evaluate(async (keys) => {
      let held = true;
      for (const key of keys) {
        document.activeElement.dispatchEvent(
          new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
        );
        for (let i = 0; i < 20; i++) await Promise.resolve();
        held &&= document.activeElement.matches("[data-row]");
      }
      return held;
    }, keys);
  await row(MESSAGES).focus();
  expect(await press(Array(10).fill("ArrowUp"))).toBe(true);
  await expect(row(MESSAGES - 10)).toBeFocused();
  expect(await press(["Home", "ArrowDown", "ArrowDown"])).toBe(true);
  await expect(row(3)).toBeFocused();
  await expect(row(3)).toBeInViewport({ ratio: 0.99 });
  expect(await press(["End", "ArrowUp"])).toBe(true);
  await expect(row(MESSAGES - 1)).toBeFocused();
});

test("scrolling back leaves focus and a selection alone", async ({ page }) => {
  await open(page, "#chat");
  const row = page.locator(`[aria-posinset="${MESSAGES - 3}"]`);
  await page.locator(`[aria-posinset="${MESSAGES}"]`).focus();
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowUp");
  await expect(row).toBeFocused();
  const selected = await row.evaluate((row) => {
    getSelection().selectAllChildren(row.querySelector("p"));
    return `${getSelection()}`;
  });
  expect(selected.length).toBeGreaterThan(3);
  for (let i = 0; i < 6; i++) {
    // Each step brings new rows in above.
    await page.evaluate(() => document.querySelector(".timeline").scrollBy(0, -500));
    await settled(page);
  }
  await expect(row).toBeFocused();
  expect(await page.evaluate(() => `${getSelection()}`)).toBe(selected);
});

test("keyboard: signs in and sends", async ({ page }) => {
  await open(page);
  if ((await page.evaluate(() => document.activeElement?.tagName)) === "BODY") {
    await page.keyboard.press("Tab");
  }
  await page.keyboard.type("eli@example.test");
  await page.keyboard.press("Tab");
  await page.keyboard.type("synthetic-password");
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await probe(page)).screen).toBe("Chat");
  await settled(page);
  await page.keyboard.type("Sent by keyboard");
  await expect.poll(async () => (await probe(page)).draft).toBe("Sent by keyboard");
  await page.keyboard.press("Enter");
  await expect
    .poll(() => probe(page))
    .toMatchObject({ messages: MESSAGES + 1, last: "Sent by keyboard", draft: "" });
});

const WORDS = [
  { language: "Japanese", steps: ["に", "にほ", "にほんご"], text: "日本語" },
  { language: "Chinese", steps: ["n", "ni", "ni hao"], text: "你好" },
  { language: "Korean", steps: ["ㅎ", "하", "한"], text: "한" },
];

test("composition: Chromium's own input path", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "Only Chromium lets a test drive its composition.");
  await open(page, "#chat");
  await page.keyboard.type("a ");
  const session = await page.context().newCDPSession(page);
  let expected = "a ";
  for (const { steps, text } of WORDS) {
    for (const step of steps) {
      await session.send("Input.imeSetComposition", {
        text: step,
        selectionStart: step.length,
        selectionEnd: step.length,
      });
      await expect.poll(async () => (await probe(page)).draft).toBe(expected + step);
    }
    await session.send("Input.insertText", { text });
    expected += text;
    await expect.poll(async () => (await probe(page)).draft).toBe(expected);
  }
  expect((await probe(page)).messages).toBe(MESSAGES);
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await probe(page)).last).toBe(expected);
});

test("composition: scripted events, and Enter accepts without sending", async ({ page }) => {
  await open(page, "#chat");
  let expected = "";
  for (const { steps, text } of WORDS) {
    await page.evaluate(
      ({ steps, text }) => {
        const area = document.activeElement;
        const from = area.selectionStart;
        const fire = (type, data) =>
          area.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
        const input = (type, data, composing) =>
          area.dispatchEvent(
            new InputEvent(type, {
              data,
              inputType: "insertCompositionText",
              isComposing: composing,
              bubbles: true,
            }),
          );
        let length = 0;
        const put = (value) => {
          input("beforeinput", value, true);
          fire("compositionupdate", value);
          area.setRangeText(value, from, from + length, "end");
          length = value.length;
          input("input", value, true);
        };
        fire("compositionstart", "");
        for (const step of steps) put(step);
        put(text);
        const enter = { key: "Enter", code: "Enter", bubbles: true, cancelable: true };
        // Chromium and Firefox send Enter inside the composition.
        area.dispatchEvent(
          new KeyboardEvent("keydown", { ...enter, keyCode: 229, isComposing: true }),
        );
        fire("compositionend", text);
        // WebKit sends it afterwards.
        area.dispatchEvent(new KeyboardEvent("keydown", { ...enter, keyCode: 229 }));
      },
      { steps, text },
    );
    expected += text;
    await expect.poll(async () => (await probe(page)).draft).toBe(expected);
    expect((await probe(page)).messages).toBe(MESSAGES);
  }
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await probe(page)).last).toBe(expected);
});

test("copy: the composer's own text", async ({ page }) => {
  await open(page, "#chat");
  await page.keyboard.type("twice ");
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("ControlOrMeta+c");
  await page.keyboard.press("ControlOrMeta+v");
  await page.keyboard.press("ControlOrMeta+v");
  await expect.poll(async () => (await probe(page)).draft).toBe("twice twice ");
});

test("copy: message text selected with the pointer", async ({ page }) => {
  test.skip(phone(test.info()), "Selection handles on a phone need a device.");
  await open(page, "#chat");
  await page.mouse.move(250, 300);
  await page.mouse.down();
  await page.mouse.move(400, 360, { steps: 5 });
  await page.mouse.move(700, 420, { steps: 5 });
  await page.mouse.up();
  await page.keyboard.press("ControlOrMeta+c");
  await page.mouse.click(500, 765);
  await page.keyboard.press("ControlOrMeta+v");
  await expect.poll(async () => (await probe(page)).draft.length).toBeGreaterThan(10);
});

test("text at 200% grows and stays usable", async ({ page }) => {
  await open(page, "#chat");
  const before = await page.screenshot();
  // What a larger default text size in the browser's settings does.
  await page.evaluate(() => document.documentElement.style.setProperty("font-size", "200%"));
  await settled(page);
  const after = await page.screenshot();
  await test.info().attach("text-200", { body: after, contentType: "image/png" });
  expect(before.equals(after), "the page ignores the text size").toBe(false);
  const fits = await page.evaluate(
    () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
  );
  expect(fits).toBe(true);
  await page.keyboard.type("still here");
  await expect.poll(async () => (await probe(page)).draft).toBe("still here");
});

test("page zoom at 200% reflows", async ({ browser, baseURL }) => {
  const context = await browser.newContext({
    baseURL,
    viewport: { width: 640, height: 400 },
    deviceScaleFactor: 2,
  });
  const page = await context.newPage();
  await open(page, "#chat");
  const fits = await page.evaluate(
    () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
  );
  expect(fits).toBe(true);
  await page.keyboard.type("zoomed");
  await expect.poll(async () => (await probe(page)).draft).toBe("zoomed");
  await test.info().attach("zoom-200", {
    body: await page.screenshot(),
    contentType: "image/png",
  });
  await context.close();
});

test("reduced motion stops transitions", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page, "#chat");
  await page.mouse.move(100, 100);
  const moving = await page.evaluate(
    () =>
      document.getAnimations().length +
      [...document.querySelectorAll("*")].filter(
        (e) => parseFloat(getComputedStyle(e).transitionDuration) > 0,
      ).length,
  );
  expect(moving).toBe(0);
});

/** How far the element is from its end. Rows below the view are all measured. */
const fromEnd = (page, selector) =>
  page.evaluate((selector) => {
    const list = document.querySelector(selector);
    return list.scrollHeight - list.scrollTop - list.clientHeight;
  }, selector);

/** Scrolls up the same way each time, then waits until everything rests. */
async function scrollUp(page, selector, moved = async () => {}) {
  if (phone(test.info())) {
    const session = await page.context().newCDPSession(page);
    for (let swipe = 0; swipe < 12; swipe++) {
      const touch = (type, y) =>
        session.send("Input.dispatchTouchEvent", {
          type,
          touchPoints: type === "touchEnd" ? [] : [{ x: 200, y }],
        });
      await touch("touchStart", 300);
      for (let y = 330; y <= 600; y += 30) {
        await touch("touchMove", y);
        await page.waitForTimeout(8);
      }
      await touch("touchEnd");
      await page.waitForTimeout(50);
    }
  } else {
    await page.mouse.move(700, 400);
    for (let i = 0; i < 150; i++) {
      await page.mouse.wheel(0, -240);
      await page.waitForTimeout(16);
    }
  }
  await moved();
  let before = -1;
  let now = await fromEnd(page, selector);
  while (now !== before) {
    before = now;
    await page.waitForTimeout(400);
    now = await fromEnd(page, selector);
  }
  return now;
}

test("scrolls 10,000 messages", async ({ page, browserName }) => {
  test.skip(phone(test.info()) && browserName !== "chromium", "No scripted touch scrolling.");
  // How far this browser on this machine goes in a page with nothing to do.
  await page.goto("about:blank");
  await page.setContent(
    `<body style="margin:0"><div id="plain" style="height:100vh;overflow-y:scroll">
      <div style="height:700000px"></div></div>`,
  );
  await page.evaluate(() => document.querySelector("#plain").scrollTo(0, 700_000));
  const plain = await scrollUp(page, "#plain");
  measure("scrollPlain", plain.toFixed(0));
  expect(plain, "the machine delivers scrolling at all").toBeGreaterThan(2000);

  const problems = await open(page, "#chat");
  const session = browserName === "chromium" ? await page.context().newCDPSession(page) : null;
  if (session) await session.send("Performance.enable");
  const cost = async () =>
    session &&
    Object.fromEntries(
      (await session.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]),
    );
  const start = await cost();
  await page.evaluate(() => {
    window.frames_ = [];
    let last = performance.now();
    const tick = (now) => {
      window.frames_.push(now - last);
      last = now;
      window.timer_ = requestAnimationFrame(tick);
    };
    window.timer_ = requestAnimationFrame(tick);
  });
  let frames = [];
  let end = null;
  const list = await scrollUp(page, ".timeline", async () => {
    frames = await page.evaluate(() => {
      cancelAnimationFrame(window.timer_);
      return window.frames_.slice(1).sort((a, b) => a - b);
    });
    end = await cost();
  });
  const at = (q) => frames[Math.min(frames.length - 1, Math.floor(frames.length * q))].toFixed(1);
  measure("scrollList", list.toFixed(0));
  measure("scrollP50", at(0.5));
  measure("scrollP95", at(0.95));
  measure("scrollMax", at(1));
  if (end) {
    const busy = (end.TaskDuration - start.TaskDuration) * 1000;
    measure("scrollTaskPerFrame", (busy / frames.length).toFixed(2));
    measure("heapMB", (end.JSHeapUsedSize / 1e6).toFixed(1));
  }
  // The list may cost a little of a fling, but it must not stop one.
  expect(list).toBeGreaterThan(plain * 0.8);
  // It rests on drawn rows, not on a blank stretch.
  const { x, y, width, height } = await page.locator(".timeline").boundingBox();
  const row = await page.evaluate(
    ([x, y]) => !!document.elementFromPoint(x, y)?.closest("[data-row]"),
    [x + width / 2, y + height / 2],
  );
  expect(row).toBe(true);
  expect(problems).toEqual([]);
});

test("starts", async ({ browser, baseURL }) => {
  const times = [];
  for (let i = 0; i < 5; i++) {
    const context = await browser.newContext({ baseURL });
    const page = await context.newPage();
    await page.goto("?theme=dark#chat");
    const handle = await page.waitForFunction(
      () =>
        window.auloraProbe?.() &&
        new Promise((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done(performance.now()))),
        ),
      null,
      { polling: "raf", timeout: 30_000 },
    );
    times.push(await handle.jsonValue());
    await context.close();
  }
  measure("startMs", times.sort((a, b) => a - b)[2].toFixed(0));
});
