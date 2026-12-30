// What owners change about the server itself.
import { expect, heading, stage, test, view } from "./people.mjs";

const part = (page, name) => view(page).getByRole("region", { name, exact: true });
const field = (page, name) => view(page).getByRole("textbox", { name, exact: true });
const GIB = 2 ** 30;

test("storage has limits, and two owners don't undo each other", async ({ owner }) => {
  const { storage } = await owner.ask("administration.overview");
  const limits = (quotaBytes, maxUploadBytes) =>
    owner.run("administration.set_storage", { quotaBytes, maxUploadBytes });
  try {
    await limits(60 * GIB, GIB);
    const page = await owner.open("/admin/storage");
    await expect(heading(page)).toHaveText("Storage");
    const [all, largest] = [field(page, "All files together"), field(page, "Largest upload")];
    await expect(all).toHaveValue("60 GiB");
    await expect(largest).toHaveValue("1 GiB");

    // With the keyboard alone, and with an amount that isn't one.
    await all.focus();
    await all.fill("a lot");
    await page.keyboard.press("Enter");
    await expect(view(page).getByText(/^Enter a size such as/)).toBeVisible();
    // The server has a rule of its own, and its words show.
    await all.fill("1 MiB");
    await page.keyboard.press("Enter");
    const refusal = page.getByText("The largest upload can't exceed the storage quota.");
    await expect(refusal).toBeVisible();

    // Somebody else changes it while this one is being typed.
    await all.fill("70 GiB");
    await limits(80 * GIB, GIB);
    await expect(view(page).getByText("Somebody else has changed this meanwhile.")).toBeVisible();
    await expect(all).toHaveValue("70 GiB");
    await view(page).getByRole("button", { name: "Save" }).click();
    await expect(view(page).getByText("Choose first which text to keep.")).toBeVisible();
    await view(page).getByRole("button", { name: "Keep mine" }).click();
    await view(page).getByRole("button", { name: "Save" }).click();
    await expect
      .poll(async () => (await owner.ask("administration.overview")).storage.quotaBytes)
      .toBe(70 * GIB);
    // What wasn't touched follows by itself.
    await limits(70 * GIB, 2 * GIB);
    await expect(largest).toHaveValue("2 GiB");
  } finally {
    await limits(storage.quotaBytes, storage.maxUploadBytes);
  }
});

test("a variable is found, changed and reset", async ({ owner }) => {
  const page = await owner.open("/admin/variables");
  await field(page, "Find a variable").fill("turn_ttl");
  await expect(view(page).getByText("1 variable", { exact: true })).toBeVisible();
  await view(page).getByRole("button", { name: "Change: TURN_TTL_SECONDS" }).click();
  const value = field(page, "New value of TURN_TTL_SECONDS");
  await value.fill("5");
  await value.press("Enter");
  // It is refused, and stays there to be put right.
  await expect(view(page).getByRole("alert").filter({ hasText: /\S/ })).toBeVisible();
  await expect(value).toHaveValue("5");
  await value.fill("3700");
  await value.press("Enter");
  await expect(value).toHaveCount(0);
  await expect(view(page).getByText(/^Set here .*: 3700$/)).toBeVisible();
  await view(page).getByRole("combobox", { name: "Show" }).selectOption("Changed here");
  await expect(view(page).getByText("1 variable", { exact: true })).toBeVisible();
  await view(page).getByRole("button", { name: "Reset: TURN_TTL_SECONDS" }).click();
  await expect(view(page).getByText("0 variables", { exact: true })).toBeVisible();
});

test.describe("when a reset is refused", () => {
  // The browser may keep what goes through a service worker from the test.
  test.use({ serviceWorkers: "block" });

  test("its variable says so", async ({ owner }) => {
    const settings = "/v2/admin/settings";
    await owner.post(settings, { set: [["TURN_TTL_SECONDS", "3700"]] });
    try {
      const page = await owner.open("/admin/variables");
      const name = page.getByText("TURN_TTL_SECONDS", { exact: true });
      const row = view(page).getByRole("listitem").filter({ has: name });
      const reset = row.getByRole("button", { name: "Reset: TURN_TTL_SECONDS" });
      await expect(reset).toBeVisible();
      const json = { code: "unavailable", message: "The disk is full." };
      const refuse = (route) => route.fulfill({ status: 503, json });
      await owner.context.route(`**${settings}`, refuse);
      await reset.click();
      await expect(row.getByRole("alert")).toHaveText("The disk is full.");
      await owner.context.unroute(`**${settings}`, refuse);
      await reset.click();
      await expect(reset).toHaveCount(0);
      await expect(row.getByRole("alert")).toHaveText("");
    } finally {
      await owner.post(settings, { clear: ["TURN_TTL_SECONDS"] }).catch(() => null);
    }
  });
});

test.describe("when an answer is late", () => {
  test.use({ serviceWorkers: "block" });

  test("a variable that somebody goes on changing stays open", async ({ owner }) => {
    const settings = "/v2/admin/settings";
    const held = [];
    const wait = async (route) => {
      await new Promise((go) => held.push(go));
      await route.continue();
    };
    const release = async () => {
      await expect.poll(() => held.length).toBe(1);
      held.pop()();
    };
    await owner.context.route(`**${settings}`, wait);
    try {
      const page = await owner.open("/admin/variables");
      await field(page, "Find a variable").fill("turn_ttl");
      const change = view(page).getByRole("button", { name: "Change: TURN_TTL_SECONDS" });
      const value = field(page, "New value of TURN_TTL_SECONDS");
      const said = page.locator("body > .quiet");
      await change.click();
      await value.fill("3700");
      await value.press("Enter");
      await expect.poll(() => held.length).toBe(1);
      await value.fill("3800");
      await release();
      await expect(said).toContainText("What you have changed since is still here.");
      await expect(view(page).getByText(/^Set here .*: 3700$/)).toBeVisible();
      await expect(value).toHaveValue("3800");
      // The list was drawn again beside it.
      await expect(value).toBeFocused();
      await value.press("Enter");
      await release();
      await expect(value).toHaveCount(0);
      await expect(view(page).getByText(/^Set here .*: 3800$/)).toBeVisible();

      // The same for a reset.
      await change.click();
      await view(page).getByRole("button", { name: "Reset: TURN_TTL_SECONDS" }).click();
      await expect.poll(() => held.length).toBe(1);
      await value.fill("3900");
      await release();
      await expect(view(page).getByText(/^Set here/)).toHaveCount(0);
      await expect(value).toHaveValue("3900");
    } finally {
      for (const go of held.splice(0)) go();
      await owner.context.unroute(`**${settings}`, wait);
      await owner.post(settings, { clear: ["TURN_TTL_SECONDS"] }).catch(() => null);
    }
  });
});

test("the server's own secrets are never shown", async ({ owner }) => {
  const page = await owner.open("/admin/variables");
  await field(page, "Find a variable").fill("encryption_key");
  await expect(view(page).getByText("AULORA_ENCRYPTION_KEY", { exact: true })).toBeVisible();
  // Public test material: 32 zero bytes.
  await expect(view(page).getByText("AAAAAAAA")).toHaveCount(0);
  const change = view(page).getByRole("button", { name: /^Change: AULORA_ENCRYPTION_KEY/ });
  await expect(change).toHaveCount(0);
});

test("a backup is asked for once", async ({ owner }) => {
  const page = await owner.open("/admin/backups");
  const make = view(page).getByRole("button", { name: "Make a backup now" });
  const busy = view(page).getByRole("button", { name: "One is being made" });
  await expect(make.or(busy)).toBeVisible();
  // Nothing carries it out here, so the one of an earlier run still waits.
  if (await make.isVisible()) await make.click();
  await expect(busy).toBeDisabled();
  await expect(part(page, "The last ones").getByText(/someone asked for it/).first()).toBeVisible();
});

test("updates say that nothing here carries them out", async ({ owner }) => {
  const page = await owner.open("/admin/updates");
  const { currentVersion } = await owner.ask("operations.updates");
  await expect(part(page, "Aulora").getByText(`Version ${currentVersion}`)).toBeVisible();
  await expect(view(page).getByText(/^Nothing on this server carries out updates/)).toBeVisible();
  await expect(view(page).getByRole("button", { name: "Look for a new version" })).toHaveCount(0);
});

// A key in the right form would be sent to the licensing server, so no test has one.
test("what isn't a license key is refused", async ({ owner }) => {
  const page = await owner.open("/admin/license");
  await expect(part(page, "License")).toBeVisible();
  const key = view(page).getByLabel("License key", { exact: true });
  await key.fill("not-a-key");
  await key.press("Enter");
  await expect(view(page).getByText("Paste an AULORA2 subscription license key.")).toBeVisible();
  await expect(key).toHaveValue("not-a-key");
  const ask = view(page).getByRole("button", { name: "Ask the licensing server now" });
  await expect(ask).toHaveCount(0);
});

// Otherwise the service worker has every part.
test.describe("without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("the pages about the server come only when they are opened", async ({ owner }) => {
    await stage(owner.context, "lose", { file: "part-server" });
    const page = await owner.open("/admin");
    await view(page).getByRole("link", { name: "Backups" }).click();
    await expect(page.getByText(/^This part of Aulora couldn't be loaded/)).toBeVisible();
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    const none = view(page).getByText("There is none yet.");
    await expect(part(page, "The last ones").or(none)).toBeVisible();
  });
});

test("a member who isn't an owner sees none of it", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  // Bit 22 is `Administrator`, which is everything in the workspace, and still no owner.
  const permissions = String(1 << 22);
  const role = await owner.run("access.create_role", { name: "warden", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  const page = await theo.open("/admin");
  await expect(view(page).getByRole("link", { name: "Webhooks" })).toBeVisible();
  for (const name of ["Storage", "Variables", "Backups", "Updates", "License"]) {
    await expect(view(page).getByRole("link", { name })).toHaveCount(0);
  }
  await page.goto("/admin/variables");
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
});
