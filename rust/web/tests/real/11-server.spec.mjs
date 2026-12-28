// What owners see of the server itself.
import { expect, heading, stage, test, view } from "./people.mjs";

/** The list under this heading. */
const part = (page, name) => view(page).getByRole("region", { name });

test("an owner sees how the server is and what is on it", async ({ owner }) => {
  const page = await owner.open("/admin");
  await view(page).getByRole("link", { name: "Server" }).click();
  await expect(heading(page)).toHaveText("Server");
  await expect(part(page, "How it is")).toBeVisible();
  const { storage, version } = await owner.ask("administration.overview");
  expect(storage.maxUploadBytes).toBeLessThanOrEqual(16 * 2 ** 30);
  await expect(part(page, "What is on it").getByText("Largest upload")).toBeVisible();
  await expect(part(page, "Versions").getByText(version, { exact: true })).toBeVisible();

  // Somebody else changes a limit. The page follows by itself.
  const largest = (maxUploadBytes) =>
    owner.run("administration.set_storage", { quotaBytes: 0, maxUploadBytes });
  try {
    await largest(16 * 2 ** 30);
    await expect(part(page, "What is on it").getByText("16 GiB", { exact: true })).toBeVisible();
  } finally {
    await largest(storage.maxUploadBytes);
  }
});

test("the page of the server says from when it is, and goes on", async ({ owner }) => {
  const page = await owner.open("/admin/server");
  const members = part(page, "What is on it").getByText("Members and bots");
  await expect(members).toBeVisible();
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(view(page).getByText(/^You're offline. This is from /)).toBeVisible();
  // What was there stays there.
  await expect(members).toBeVisible();
  await stage(owner.context, "outage", { on: false });
  await expect(view(page).getByText(/^You're offline/)).toHaveCount(0, { timeout: 30_000 });
  await expect(members).toBeVisible();
});

test("only owners see the server", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  // Bit 22 is `Administrator`, which is everything in the workspace, and still no owner.
  const permissions = String(1 << 22);
  const role = await owner.run("access.create_role", { name: "steward", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  const page = await theo.open("/admin");
  await expect(view(page).getByRole("link", { name: "Roles" })).toBeVisible();
  await expect(view(page).getByRole("link", { name: "Server" })).toHaveCount(0);
  await page.goto("/admin/server");
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
  await expect(part(page, "How it is")).toHaveCount(0);
});
