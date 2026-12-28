// The parts under the views: storage, the connection, the gate, the worker
// and the guest page's separation.
import { expect, measure, phone, pusher, start, test } from "./support.mjs";

test.describe("version gate", () => {
  test("opens, blocks an old client and names a 1.x server", async ({ page, server, rust }) => {
    await start(page);
    expect(await rust("gate", "2.0.0")).toMatch(/^Open/);
    await server("server", { minimum: "2.1.0" });
    expect(await rust("gate", "2.0.0")).toMatch(/^OldClient/);
    await server("server", { kind: "old" });
    expect(await rust("gate", "2.0.0")).toBe("OldServer");
    await server("server", { kind: "broken" });
    expect(await rust("gate", "2.0.0")).toBe("Unknown");
    await page.context().setOffline(true);
    expect(await rust("gate", "2.0.0")).toBe("Offline");
  });
});

test("a crash says so outside of the client, and offers to reload", async ({
  page,
  rust,
  crashes,
}) => {
  await start(page);
  await rust("crash").catch(() => null);
  const notice = page.getByRole("alert");
  await expect(notice).toContainText("Aulora has stopped working on this page.");
  // Where, and not with which words.
  await expect.poll(() => crashes.length).toBe(1);
  expect(crashes.pop()).toMatch(/^Aulora stopped at .*lib\.rs:\d+/);
  await notice.getByRole("link", { name: "Reload" }).click();
  await expect(notice).toHaveCount(0);
  expect(await rust("id_is_valid")).toBe(true);
});

test.describe("connection", () => {
  const followed = (rust) => rust("followed");

  test("stays off without a session, then follows a stream", async ({ page, server, rust }) => {
    await start(page);
    expect(await rust("id_is_valid")).toBe(true);
    await rust("connect");
    await expect.poll(async () => (await followed(rust)).link).toBe("SignedOut");
    const { log } = await server("log");
    expect(log.filter((entry) => entry.frame)).toEqual([]);

    await server("sign-in");
    // The page can't read it.
    expect(await page.evaluate(() => document.cookie)).toBe("");
    await rust("signed_in");
    await rust("follow");
    await expect.poll(async () => (await followed(rust)).messages.length).toBe(100);
    await server("post", { body: "hello" });
    await expect.poll(async () => (await followed(rust)).messages.at(-1)).toBe(10_001);
  });

  test("resumes after a drop without a gap or a repeat", async ({ page, server, rust }) => {
    await start(page);
    await server("sign-in");
    await rust("connect");
    await rust("follow");
    await expect.poll(async () => (await followed(rust)).messages.length).toBe(100);
    await server("log");
    await server("drop");
    for (let i = 0; i < 5; i++) await server("post", { body: `while away ${i}` });
    await expect.poll(async () => (await followed(rust)).messages.at(-1)).toBe(10_005);
    const { messages, updates } = await followed(rust);
    expect(messages).toEqual(Array.from({ length: 105 }, (_, i) => 9901 + i));
    expect(updates.filter((kind) => kind === "snapshot")).toHaveLength(1);
    const { log } = await server("log");
    const cursors = log.flatMap((e) => (e.frame?.type === "subscribe" ? [e.frame.cursor] : []));
    expect(cursors.every((cursor) => cursor >= 10_000)).toBe(true);
  });

  test("a lost answer sends the same operation once more, not twice", async ({
    page,
    server,
    rust,
  }) => {
    await start(page);
    await server("sign-in");
    await rust("connect");
    await expect.poll(async () => (await followed(rust)).link).toBe("Online");
    await server("lose-next-answer");
    expect(await rust("say", "once")).toEqual({ seq: 10_001 });
    const { log, messages } = await server("log");
    const sent = log.flatMap((e) => (e.frame?.type === "command" ? [e.frame] : []));
    expect(sent).toHaveLength(2);
    expect(sent[0].op).toBe(sent[1].op);
    expect(messages).toBe(10_001);
  });

  test("an ended session stops everything", async ({ page, server, rust }) => {
    await start(page);
    await server("sign-in");
    await rust("connect");
    await rust("follow");
    await expect.poll(async () => (await followed(rust)).link).toBe("Online");
    await server("sign-out");
    await expect.poll(async () => (await followed(rust)).link).toBe("SignedOut");
    expect(await rust("say", "too late")).toEqual({ code: "sign_in_required" });
  });

  test("reconnects at once when the network returns", async ({ page, server, rust }) => {
    await start(page);
    await server("sign-in");
    await rust("connect");
    await expect.poll(async () => (await followed(rust)).link).toBe("Online");
    await page.context().setOffline(true);
    await server("drop");
    await expect.poll(async () => (await followed(rust)).link).not.toBe("Online");
    await page.context().setOffline(false);
    await expect.poll(async () => (await followed(rust)).link).toBe("Online");
  });
});

test.describe("local data", () => {
  test("a draft and an unsent operation survive a reload", async ({ page, rust }) => {
    await start(page);
    const opened = await rust("open_account", "reload");
    expect(opened).toMatchObject({ memoryOnly: null, denied: false });
    expect(await rust("save_draft", "half a thought")).toBe(true);
    expect(await rust("enqueue", "op-1")).toBe("uncertain");
    expect(await rust("due")).toBe(-1);
    expect(await rust("settle", 10_000)).toBe(true);
    // Binding the epoch is a change too, and must be stored before sending.
    await expect.poll(() => rust("due")).toBe(1);
    await page.reload();
    await start(page);
    await rust("open_account", "reload");
    expect(await rust("draft")).toBe("half a thought");
    expect(await rust("operations")).toBe(1);
  });

  test("nothing readable is stored", async ({ page, rust }) => {
    await start(page);
    await rust("open_account", "secret-name");
    await rust("save_draft", "a very private draft");
    expect(await rust("settle", 10_000)).toBe(true);
    const stored = await page.evaluate(async () => {
      const text = [];
      for (const { name } of await indexedDB.databases()) {
        text.push(name);
        const database = await new Promise((done, fail) => {
          const request = indexedDB.open(name);
          request.onsuccess = () => done(request.result);
          request.onerror = fail;
        });
        for (const store of database.objectStoreNames) {
          const values = await new Promise((done, fail) => {
            const request = database.transaction(store).objectStore(store).getAll();
            request.onsuccess = () => done(request.result);
            request.onerror = fail;
          });
          for (const value of values) {
            if (typeof value === "string") text.push(value);
            else if (value instanceof Uint8Array) text.push(new TextDecoder().decode(value));
            else {
              text.push(new TextDecoder().decode(value.sealed));
              text.push(`extractable:${value.key.extractable}`);
            }
          }
        }
        database.close();
      }
      return text.join("\n");
    });
    expect(stored).toContain("extractable:false");
    expect(stored).not.toContain("private draft");
    expect(stored).not.toContain("secret-name");
  });

  test("what IndexedDB didn't take in time is kept, and never undoes newer work", async ({
    page,
    rust,
  }) => {
    const left = () =>
      page.evaluate(() =>
        Object.entries(localStorage).filter(([key]) => key.startsWith("aulora-journal-")),
      );
    await start(page);
    await rust("open_account", "leaving");
    await rust("save_draft", "stored in time");
    expect(await rust("settle", 10_000)).toBe(true);
    expect(await left()).toEqual([]);
    // From here on the database takes nothing, as when a page is torn down.
    await page.evaluate(() => {
      IDBObjectStore.prototype.put = () => {
        throw new DOMException("The page is going away", "AbortError");
      };
    });
    await rust("save_draft", "typed at the last moment");
    await page.evaluate(() => window.dispatchEvent(new Event("pagehide")));
    const [journal] = await left();
    expect(journal[1]).not.toContain("last moment");
    await page.reload();
    await start(page);
    await rust("open_account", "leaving");
    expect(await rust("draft")).toBe("typed at the last moment");
    expect(await left()).toEqual([]);

    await rust("save_draft", "newer");
    expect(await rust("settle", 10_000)).toBe(true);
    // As if the browser had stopped before it could remove the old journal.
    await page.evaluate(([key, value]) => localStorage.setItem(key, value), journal);
    await page.reload();
    await start(page);
    await rust("open_account", "leaving");
    expect(await rust("draft")).toBe("newer");
    expect(await left()).toEqual([]);
  });

  test("the first words on a new device are kept, however fast the tab closes", async ({
    page,
    rust,
  }) => {
    await start(page);
    // In one go, with a database that takes nothing once the account is open.
    await page.evaluate(async () => {
      const link = document.querySelector('link[rel="modulepreload"]');
      const module = await import(link.href);
      await module.open_account("newcomer");
      IDBObjectStore.prototype.put = () => {
        throw new DOMException("The page is going away", "AbortError");
      };
      module.save_draft("my first words");
      window.dispatchEvent(new Event("pagehide"));
    });
    await page.reload();
    await start(page);
    await rust("open_account", "newcomer");
    expect(await rust("draft")).toBe("my first words");
  });

  test("a second tab doesn't touch the first one's data", async ({ page, context, rust }) => {
    await start(page);
    await rust("open_account", "tabs");
    const other = await context.newPage();
    await start(other);
    const second = await other.evaluate(async () => {
      const link = document.querySelector('link[rel="modulepreload"]');
      const module = await import(link.href);
      return JSON.parse(await module.open_account("tabs"));
    });
    expect(second.memoryOnly).toMatch(/already open/);
    await other.close();
  });

  test("signing out leaves nothing behind", async ({ page, rust }) => {
    await start(page);
    await rust("open_account", "leaver");
    await rust("save_draft", "gone soon");
    await rust("settle", 10_000);
    expect(await rust("sign_out")).toBe(true);
    await page.reload();
    await start(page);
    // The block outlives the page until the server accepts the account again.
    expect(await rust("open_account", "leaver")).toMatchObject({ denied: true });
    await rust("authorize");
    expect(await rust("draft")).toBe("");
  });

  test("the browser's letters split words as ours do, and a change rebuilds the index", async ({
    page,
    rust,
  }) => {
    await start(page);
    await rust("open_account", "letters");
    for (const [text, sought, found] of [
      ["Hello, HELLO snake_case x2!", "hello SNAKE_CASE", true],
      ["ＡＢＣ ﬁle cafe\u0301", "abc file café", true],
      ["café", "cafe", false],
      ["ΟΔΥΣΣΕΥΣ", "οδυσσευς", true],
      ["οδυσσευς πάει", "ΟΔΥΣ", true],
      // The vowel signs belong to the word, or its first letter would be one.
      ["हिन्दी", "हिन्दी", true],
      ["हिन्दी", "ह", false],
      ["明日は東京タワーに行きます", "東京タワー", true],
      ["明日は東京タワーに行きます", "京東", false],
    ]) {
      expect(await rust("finds", text, sought), `${sought} in ${text}`).toBe(found);
    }
    expect(await rust("finds", "one needle", "needle")).toBe(true);
    expect(await rust("settle", 10_000)).toBe(true);
    await page.reload();
    await start(page);
    await rust("open_account", "letters");
    expect(await rust("indexed", "needle")).toBe(1);
    // As if an update of the browser had changed something about its letters.
    await page.evaluate(() => {
      const [, ...browser] = localStorage.getItem("aulora.unicode").split(" ");
      localStorage.setItem("aulora.unicode", ["other", ...browser].join(" "));
    });
    await page.reload();
    await start(page);
    await rust("open_account", "letters");
    expect(await rust("indexed", "needle")).toBe(0);
  });

  // The whole account is in memory. This says what that costs.
  for (const messages of [10_000, 100_000]) {
    test(`an account of ${messages} messages`, async ({ page, rust }) => {
      test.skip(phone() && messages > 10_000, "Phone memory needs a phone.");
      test.setTimeout(300_000);
      await start(page);
      await rust("open_account", `large-${messages}`);
      const streams = messages / 500;
      const filling = Date.now();
      for (let i = 0; i < streams; i++) {
        await rust("fill", i, 500);
        // As they would arrive: stored one channel after another.
        if (i % 10 === 9) await rust("settle", 120_000);
      }
      expect(await rust("settle", 120_000)).toBe(true);
      const label = `${messages / 1000}k`;
      measure(`fill ${label} ms`, Date.now() - filling);
      await page.reload();
      await start(page);
      const opened = await rust("open_account", `large-${messages}`);
      expect(opened.denied).toBe(false);
      const visited = await rust("visit", streams - 1);
      expect(visited.records).toBe(100);
      measure(`open ${label} ms`, opened.ms);
      measure(`open ${label} Wasm MB`, (opened.wasmBytes / 1e6).toFixed(1));
      measure(`page ${label} ms`, visited.pageMs);
      measure(`index ${label} ms`, visited.indexMs);
      const heap = await page.evaluate(() => performance.memory?.usedJSHeapSize ?? 0);
      if (heap) measure(`open ${label} JS MB`, (heap / 1e6).toFixed(1));
    });
  }
});

test.describe("pages and policy", () => {
  test("the policy stops inline code and other origins", async ({ page }) => {
    const refused = [];
    page.on("console", (line) => line.type() === "error" && refused.push(line.text()));
    await start(page);
    const ran = await page.evaluate(async () => {
      const inline = document.createElement("script");
      inline.textContent = "window.injected = true";
      document.body.append(inline);
      const image = document.createElement("div");
      image.innerHTML = '<img src="x" onerror="window.injected = true">';
      document.body.append(image);
      // The page's own script tries this. What a test evaluates itself runs
      // outside the policy in Firefox.
      const own = document.createElement("script");
      own.src = "/test/evaluate.js";
      document.body.append(own);
      const away = await fetch("https://example.com/").then(
        () => true,
        () => false,
      );
      while (!window.tried) await new Promise((done) => setTimeout(done, 20));
      return { injected: window.injected === true, evaluated: window.evaluated, away };
    });
    expect(ran).toEqual({ injected: false, evaluated: [], away: false });
    expect(refused.length).toBeGreaterThan(0);
  });

  test("the guest page is a program of its own", async ({ page, server }) => {
    await server("sign-in");
    const requests = [];
    page.on("request", (request) => requests.push(request));
    await page.goto("/call/guest#fixture-invitation-0001");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Join a call");
    await expect(page.getByRole("status")).toHaveText(/aren't available/);
    // The invitation is out of the address bar and was never sent.
    expect(page.url()).not.toContain("fixture-invitation");
    expect(requests.some((r) => r.url().includes("fixture-invitation"))).toBe(false);
    // None of the client was loaded, and nothing was stored.
    expect(requests.some((r) => /assets\/app/.test(r.url()))).toBe(false);
    const left = await page.evaluate(async () => ({
      databases: (await indexedDB.databases()).length,
      keys: localStorage.length + sessionStorage.length,
      workers: (await navigator.serviceWorker?.getRegistrations())?.length ?? 0,
    }));
    expect(left).toEqual({ databases: 0, keys: 0, workers: 0 });
    // A member's cookie exists here and still isn't sent.
    for (const request of requests.filter((r) => r.url().includes("/v2/"))) {
      expect((await request.allHeaders()).cookie).toBeUndefined();
    }
  });

  test("a guest link without an invitation says so", async ({ page }) => {
    await page.goto("/call/guest");
    await expect(page.getByRole("status")).toHaveText(/incomplete/);
  });
});

test.describe("service worker", () => {
  // Browsers refuse a worker whose certificate they doubt, and plain
  // localhost has none.
  const plain = "http://localhost:38300/";
  const register = (page) =>
    page.evaluate(async () => {
      await navigator.serviceWorker.register("/sw.js");
      await navigator.serviceWorker.ready;
    });

  test("starts the client without a network, but not the guest page", async ({
    page,
    context,
    browserName,
  }) => {
    test.skip(browserName === "webkit", "Playwright's WebKit can't go offline under a worker.");
    await start(page, plain);
    await register(page);
    await page.reload();
    await expect.poll(() => page.evaluate(() => !!navigator.serviceWorker.controller)).toBe(true);
    await context.setOffline(true);
    await start(page, `${plain}chat/c1`);
    await page.goto(`${plain}licences.html`);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Licences");
    const guest = await page.goto(`${plain}call/guest`).then(
      () => "loaded",
      () => "failed",
    );
    expect(guest).toBe("failed");
  });

  // Runs in both of Chromium's builds. Full Chromium is the browser that people
  // have. The headless shell, which the other checks use, denies notifications
  // even after a test grants them, so there the refusal has to be recorded. If
  // that fails one day because it shows them, expect the same as in Chromium.
  test("a wake shows nothing of what the push carried @notifications", async ({
    page,
    context,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "Only Chromium lets a test deliver a push.");
    const origin = "http://localhost:38300";
    await context.grantPermissions(["notifications"], { origin });
    await start(page, plain);
    await register(page);
    const push = await pusher(page, origin);
    await page.evaluate(() => {
      window.wakes = [];
      navigator.serviceWorker.addEventListener("message", (event) => window.wakes.push(event.data));
    });
    // The page learns that something happened, and nothing more.
    await push();
    await expect
      .poll(() => page.evaluate(() => window.wakes.filter(({ type }) => type === "wake")))
      .toEqual([{ type: "wake" }]);
    // Now without a page of the client, so that the notification has to show.
    await page.goto(`${plain}call/guest`);
    await push();
    const outcome = () =>
      page.evaluate(async () => {
        const registration = await navigator.serviceWorker.getRegistration("/");
        const all = await registration.getNotifications();
        const note = await caches.match("/unshown-notification", { cacheName: "aulora-notes" });
        return {
          shown: all.map(({ title, body, data }) => ({ title, body, data })),
          refused: note ? await note.text() : null,
        };
      });
    if (test.info().project.name === "chromium-full") {
      // The server of this test knows of no wake, so it can only say that there is something.
      const body = "Something new is waiting for you.";
      const shown = [{ title: "Aulora", body, data: { open: null } }];
      await expect.poll(outcome).toEqual({ shown, refused: null });
    } else {
      const refused = expect.stringMatching(/^TypeError: .*No notification permission/);
      await expect.poll(outcome).toEqual({ shown: [], refused });
    }
  });
});
