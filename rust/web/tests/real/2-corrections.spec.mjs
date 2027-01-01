// Another text for a message, while the same message changes somewhere else, with the real server.
import { choose, expect, row, slow, stage, test } from "./people.mjs";

const field = (page) =>
  page.getByRole("dialog", { name: "Edit message" }).getByRole("textbox", { name: "Text" });
const button = (page, name) => page.getByRole("button", { name, exact: true });
const earlier = (page) => page.getByText(/^You began this change earlier/);

test("a correction shows what another device wrote before it goes over that", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("two-devices");
  const sent = await owner.say(id, "We met at ten");
  const page = await owner.open(`/chat/${id}`);
  await choose(page, "We met at ten", "Edit");
  await field(page).fill("We meet at ten");
  // The phone changes the time.
  await owner.run("chat.edit", { message: sent.id, body: "We met at eleven" });
  const theirs = page.getByText("This message was changed somewhere else meanwhile.");
  await expect(theirs).toBeVisible();
  await expect(field(page)).toHaveValue("We meet at ten");
  // There is only the question now.
  await expect(button(page, "Save")).toHaveCount(0);
  await button(page, "Leave it").click();
  await expect(field(page)).toHaveCount(0);
  await expect(row(page, "We met at eleven")).toBeVisible();

  // What is left from before is shown beside what the message says now.
  await choose(page, "We met at eleven", "Edit");
  await expect(field(page)).toHaveValue("We met at eleven");
  await field(page).fill("We meet at eleven");
  await page.keyboard.press("Escape");
  await owner.run("chat.edit", { message: sent.id, body: "We met at noon" });
  await expect(row(page, "We met at noon")).toBeVisible();
  await choose(page, "We met at noon", "Edit");
  await expect(field(page)).toHaveValue("We meet at eleven");
  await expect(earlier(page)).toBeVisible();
  const dialog = page.getByRole("dialog", { name: "Edit message" });
  await expect(dialog.getByText("We met at noon")).toBeVisible();
  await owner.run("chat.edit", { message: sent.id, body: "We met at one" });
  await expect(theirs).toBeVisible();
  await button(page, "Replace it with mine").click();
  await expect(field(page)).toHaveCount(0);
  await expect(row(page, "We meet at eleven")).toBeVisible();
});

test("going back to the old text outlives a correction that is still on its way", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("back-again");
  await owner.say(id, "Meet at the bridge");
  const page = await owner.open(`/chat/${id}`);
  await choose(page, "Meet at the bridge", "Edit");
  await field(page).fill("Meet at the mill");
  await stage(owner.context, "slow", { ms: 4_000 });
  await button(page, "Save").click();
  await field(page).fill("Meet at the bridge");
  // Closed and opened twice before the server has heard of it.
  for (let n = 0; n < 2; n++) {
    await page.keyboard.press("Escape");
    await expect(field(page)).toHaveCount(0);
    await choose(page, "Meet at the bridge", "Edit");
    await expect(field(page)).toHaveValue("Meet at the bridge");
  }
  await page.keyboard.press("Escape");
  await expect(row(page, "Meet at the mill")).toBeVisible({ timeout: 20_000 });
  await stage(owner.context, "slow");
  await choose(page, "Meet at the mill", "Edit");
  await expect(field(page)).toHaveValue("Meet at the bridge");
  await expect(earlier(page)).toBeVisible();
  await button(page, "Save").click();
  await expect(field(page)).toHaveCount(0);
  await expect(row(page, "Meet at the bridge")).toBeVisible();
});

test("an editor that is opened again goes back to what was saved meanwhile", async ({
  owner,
  newChannel,
}) => {
  const { held, hold, release } = await slow(owner);
  const id = await newChannel("saved-meanwhile");
  await owner.say(id, "Bring a rope");
  const page = await owner.open(`/chat/${id}`);
  await choose(page, "Bring a rope", "Edit");
  await field(page).fill("Bring two ropes");
  hold();
  await button(page, "Save").click();
  await expect.poll(() => held.length).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  await expect(field(page)).toHaveCount(0);
  await choose(page, "Bring two ropes", "Edit");
  await expect(field(page)).toHaveValue("Bring two ropes");
  release();
  await expect(earlier(page)).toHaveCount(0);
  await field(page).fill("Bring three ropes");
  await button(page, "Discard my changes").click();
  await expect(field(page)).toHaveValue("Bring two ropes");
});
