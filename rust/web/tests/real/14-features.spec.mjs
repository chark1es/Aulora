// Switching parts of Aulora on, which a new server has to begin with.
import { expect, test, view } from "./people.mjs";

const box = (page, name) => view(page).getByRole("checkbox", { name, exact: true });
const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const settings = (owner) => owner.ask("access.settings");

test("boards are switched on, and somebody else has them at once", async ({ owner, member }) => {
  const switchBoards = (enabled) => owner.run("access.set_addon", { addon: "kanban", enabled });
  await switchBoards(false);
  const theo = await member("Theo Park");
  // Bit 30 is `ViewKanban`.
  const role = await owner.run("access.create_role", {
    name: "planner",
    permissions: String(1 << 30),
  });
  await owner.run("access.assign_role", { user: theo.user, role });
  const theirs = await theo.open("/chat");
  await expect(rail(theirs).getByRole("link", { name: "Chat" })).toBeVisible();
  const board = rail(theirs).getByRole("link", { name: "Board" });
  await expect(board).toHaveCount(0);

  const page = await owner.open("/admin");
  await view(page).getByRole("link", { name: "Features", exact: true }).click();
  await expect(box(page, "Boards")).not.toBeChecked();
  // With the keyboard alone.
  await box(page, "Boards").focus();
  await page.keyboard.press("Space");
  await expect(board).toBeVisible();
  await expect(box(page, "Boards")).toBeChecked();
  await board.click();
  await expect(view(theirs).getByRole("heading", { level: 1 })).toBeVisible();

  // Another owner's window follows, and switching off takes it away again. The window that
  // switched them on hears nothing for three seconds after that, and never of what it did.
  await switchBoards(false);
  await expect(box(page, "Boards")).not.toBeChecked();
  await expect(board).toHaveCount(0);
  await switchBoards(true);
  await expect(board).toBeVisible();
});

test("what the server isn't set up for can't be switched on, and says why", async ({ owner }) => {
  // The stage has no LiveKit and no app at Google. It has one at GitHub, for the tests of
  // connected accounts.
  const page = await owner.open("/admin/features");
  // What `has` gets is looked for inside each item, so it can't start at the view.
  const own = (name) => page.getByRole("checkbox", { name, exact: true });
  const row = (name) => view(page).getByRole("listitem").filter({ has: own(name) });
  for (const name of ["Scheduled calls", "Guests in calls", "Transcripts"]) {
    await expect(row(name).getByRole("status")).toContainText("has to add LiveKit first");
    await expect(box(page, name)).toBeDisabled();
  }
  for (const name of ["Calendar", "Google Drive"]) {
    await expect(row(name).getByRole("status")).toContainText(`${name} isn’t ready on this server`);
    await expect(box(page, name)).toBeDisabled();
  }
  for (const name of ["Notes", "GitHub"]) {
    await expect(box(page, name)).toBeEnabled();
    await expect(row(name).getByRole("status")).toHaveText("");
  }
});

test("one that is on without what it needs can still be switched off", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: true });
  const page = await owner.open("/admin/features");
  await expect(box(page, "Scheduled calls")).toBeChecked();
  await expect(box(page, "Scheduled calls")).toBeEnabled();
  await box(page, "Scheduled calls").click();
  await expect(box(page, "Scheduled calls")).toBeDisabled();
  expect((await settings(owner)).addons).not.toContain("scheduledCalls");
});

test("calls have limits", async ({ owner }) => {
  const before = await settings(owner);
  const page = await owner.open("/admin/features");
  try {
    const most = view(page).getByRole("textbox", { name: "Most people in one call" });
    await expect(most).toHaveValue(String(before.maxCallParticipants));
    await most.fill("90");
    await most.press("Enter");
    await expect(view(page).getByText("Enter a number from 2 to 50.")).toBeVisible();
    await most.fill("7");
    await most.press("Enter");
    await expect.poll(async () => (await settings(owner)).maxCallParticipants).toBe(7);
    await box(page, "With their cameras").click();
    await expect
      .poll(async () => (await settings(owner)).videoEnabled)
      .toBe(!before.videoEnabled);
    // Nothing else has changed on the way.
    const { voiceEnabled, screenShareEnabled, addons } = await settings(owner);
    expect({ voiceEnabled, screenShareEnabled, addons }).toEqual({
      voiceEnabled: before.voiceEnabled,
      screenShareEnabled: before.screenShareEnabled,
      addons: before.addons,
    });
  } finally {
    const { voiceEnabled, videoEnabled, screenShareEnabled, maxCallParticipants } = before;
    await owner.run("access.update_settings", {
      voiceEnabled,
      videoEnabled,
      screenShareEnabled,
      maxCallParticipants,
    });
  }
});

test("someone without the right can't get there", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  // Bit 2 is `ManageRoles`, so there is an administration for them.
  const permissions = String(1 << 2);
  const role = await owner.run("access.create_role", { name: "sorter", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  const page = await theo.open("/admin");
  await expect(view(page).getByRole("link", { name: "Roles" })).toBeVisible();
  await expect(view(page).getByRole("link", { name: "Features" })).toHaveCount(0);
  await page.goto("/admin/features");
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
  await expect(box(page, "Boards")).toHaveCount(0);
});
