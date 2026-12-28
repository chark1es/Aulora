// `auloractl update` while a page is open that no service worker helps: a first visit, or a
// private window. The next version brings another client, which has none of its files.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { expect, field, signIn, start, test, title, view } from "./page.mjs";

test.use({ serviceWorkers: "block" });

test("a page from before an update goes on and gets the rest of its files", async ({ page }) => {
  test.setTimeout(600_000);
  const parts = [];
  page.on("response", (answer) => {
    const name = /\/assets\/part-([a-z_]+)\./.exec(answer.url())?.[1];
    if (name) parts.push({ name, status: answer.status(), type: answer.headers()["content-type"] });
  });
  await start(page);
  await expect(title(page)).toHaveText("Sign in to Aulora");
  await expect(field(page, "Email")).toBeVisible();
  expect(parts.map(({ name }) => name)).not.toContain("settings");

  const { stdout } = await promisify(execFile)(
    process.env.CTL,
    ["update", "--yes", "--dir", process.env.SITE_DIR],
    { timeout: 480_000 },
  );
  console.log(stdout);
  const answers = () => page.request.get("/v2/config").then((answer) => answer.status(), () => 0);
  await expect.poll(answers, { timeout: 60_000 }).toBe(200);

  const before = parts.length;
  // The same page: nothing here loads it again. Docker may still be changing its networks, and
  // Chromium breaks off every request when one comes or goes. The page says so, and whoever reads
  // that tries again.
  await signIn(page).catch(async (failure) => {
    const lost = page.getByRole("alert").filter({ hasText: "Can’t reach the server" });
    if (!(await lost.isVisible())) throw failure;
    await signIn(page);
  });
  await page.getByRole("navigation", { name: "Aulora" }).getByRole("link", { name: "Settings" }).click();
  await expect(field(view(page), "Name")).toBeVisible();
  await expect(page.getByText(/^This part of Aulora couldn't be loaded/)).toHaveCount(0);
  const later = parts.slice(before);
  expect(later.map(({ name }) => name)).toContain("settings");
  for (const part of later) expect(part).toMatchObject({ status: 200, type: "application/wasm" });
});
