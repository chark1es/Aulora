// The error log: what is in it, what is taken out, and that it helps before signing in too.
import { readFileSync } from "node:fs";
import { SITE, expect, heading, stage, test, view } from "./people.mjs";

/** Tells the page of an error that nobody caught, as the browser does. */
const fault = (page, message) =>
  page.evaluate((text) => window.dispatchEvent(new ErrorEvent("error", { message: text })), message);

test("the error log shows all that it gives away, and nothing private", async ({ owner }) => {
  const page = await owner.open("/settings");
  await view(page).getByRole("link", { name: "Error log" }).click();
  await expect(heading(page)).toHaveText("Error log");
  const report = view(page).getByRole("group", { name: "Report" });
  await expect(report).toContainText("Aulora error log");
  await expect(report).toContainText("Server: connected");
  await expect(report).toContainText("info connection: online");
  // It follows what happens while it is open.
  await fault(page, "Cannot open https://chat.example/x?token=abc for eli@example.test");
  await expect(report).toContainText("error page: Cannot open [link] for [address]");
  await fault(page, "Again");
  await fault(page, "Again");
  await expect(report).toContainText("error page: Again (×2)");
  await view(page)
    .getByRole("textbox", { name: /^What did you do/ })
    .fill("I wrote to eli@example.test");
  await expect(report).toContainText("I wrote to [address]");
  await expect(report).not.toContainText("example.test");

  const save = view(page).getByRole("button", { name: "Save as a file" });
  const [download] = await Promise.all([page.waitForEvent("download"), save.click()]);
  expect(download.suggestedFilename()).toBe("aulora-error-log.txt");
  expect(readFileSync(await download.path(), "utf8")).toBe(await report.textContent());

  await view(page).getByRole("button", { name: "Clear" }).click();
  await expect(report).toContainText("Nothing went wrong on this page.");
});

// The test answers a request here, and WebKit shows it none that go through the worker.
test.describe("without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("a request that failed and a lost connection are in the error log", async ({ owner }) => {
    const page = await owner.open("/settings/log");
    const report = view(page).getByRole("group", { name: "Report" });
    await expect(report).toContainText("Server: connected");
    await stage(owner.context, "outage", { on: true });
    await expect(report).toContainText("info connection: offline");
    await expect(report).toContainText("Server: not connected");
    await stage(owner.context, "outage", { on: false });
    await expect(report).toContainText("Server: connected", { timeout: 30_000 });
    // Opening another page fails, and the log is still the one of this page.
    const refuse = (route) => route.fulfill({ status: 503, body: "" });
    await owner.context.route("**/v2/query/chat.threads", refuse);
    const rail = page.getByRole("navigation", { name: "Aulora" });
    await rail.getByRole("link", { name: /^Chat/ }).click();
    await expect(heading(page)).toHaveText("Chat");
    await expect(view(page).getByRole("region", { name: "Your threads" }).locator(".problem")).not.toBeEmpty();
    await rail.getByRole("link", { name: "Settings" }).click();
    await view(page).getByRole("link", { name: "Error log" }).click();
    await expect(view(page).getByRole("group", { name: "Report" })).toContainText(
      "error request: query/chat.threads: 503",
    );
  });
});

test("the error log is there before signing in, and knows where the last page stopped", async ({
  page,
}) => {
  await page.goto(SITE);
  await expect(page.getByRole("textbox", { name: "Email", exact: true })).toBeVisible();
  // What the client writes down when its own code fails.
  await page.evaluate(() => sessionStorage.setItem("aulora.stopped", "features/chat/src/room.rs:42:7"));
  await page.reload();
  await page.getByRole("button", { name: "Error log" }).click();
  const dialog = page.getByRole("dialog", { name: "Error log" });
  const report = dialog.getByRole("group", { name: "Report" });
  await expect(report).toContainText("Server: signed out");
  await expect(report).toContainText(
    "error client: Aulora stopped on the page before this one, at features/chat/src/room.rs:42:7",
  );
  expect(await page.evaluate(() => sessionStorage.getItem("aulora.stopped"))).toBeNull();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

test("the error log is there when the server can't be used", async ({ page }) => {
  await page.context().route(/\/\.well-known\/aulora/, (route) => route.fulfill({ status: 503, body: "" }));
  await page.goto(SITE);
  await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
  await page.getByRole("button", { name: "Error log" }).click();
  const report = page.getByRole("group", { name: "Report" });
  await expect(report).toContainText("error request: something at an address: 503");
  await expect(report).toContainText("Server: not connected");
});
