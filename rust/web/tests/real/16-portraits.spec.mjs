// Pictures of people, and the logo of the workspace.
import { SITE, expect, heading, stage, test, view } from "./people.mjs";
import { png } from "./pictures.mjs";

const PLACE = "the boat house";
const picture = (...more) => ({
  name: "me.png",
  mimeType: "image/png",
  buffer: png(320, 200, ...more),
});
const noted = () => picture(["tEXt", Buffer.from(`Location\0${PLACE}`)]);
const part = (page, name) => view(page).getByRole("region", { name, exact: true });
const choose = (page, name, file) =>
  part(page, name).getByLabel("Choose a picture").setInputFiles([file]);
/** Beside the name at the top of a person's page. */
const face = (page) => view(page).locator(".portrait .avatar").first();
const person = async (someone, user) =>
  (await someone.ask("people.by_id", { users: [user] }))[0];

test("a picture goes up without its place, and others see it at once", async ({
  owner,
  member,
}) => {
  const theo = await member("Theo Park");
  const theirs = await owner.open(`/people/${theo.user}`);
  // Until then there is the one that belongs to the account.
  await expect(face(theirs).locator("svg path").first()).toBeAttached();
  const before = await face(theirs).boundingBox();

  const page = await theo.open("/settings");
  await choose(page, "Your picture", noted());
  await expect.poll(async () => (await person(theo, theo.user)).avatar).toBeTruthy();
  // On a phone it stands below the screen, and a picture is loaded once somebody comes near it.
  await part(page, "Your picture").scrollIntoViewIfNeeded();
  for (const image of [face(theirs).locator("img"), face(page).locator("img")]) {
    await expect.poll(() => image.evaluate((one) => one.naturalWidth)).toBeGreaterThan(0);
  }
  // Nothing moves when it arrives.
  expect(await face(theirs).boundingBox()).toEqual(before);

  const { avatar } = await person(theo, theo.user);
  const [file] = await owner.ask("attachments.get", { ids: [avatar] });
  for (const address of [file.url, file.thumbnailUrl].filter(Boolean)) {
    const body = await (await owner.context.request.get(`${SITE}${address}`)).body();
    expect(body.length).toBeGreaterThan(0);
    expect(body.includes(PLACE)).toBe(false);
  }

  await part(page, "Your picture").getByRole("button", { name: "Remove it" }).click();
  await expect(face(theirs).locator("img")).toHaveCount(0);
  await expect(face(theirs).locator("svg path").first()).toBeAttached();
  expect((await person(owner, theo.user)).avatar).toBeNull();
});

test("a picture that can't be cleaned is refused, and nobody is asked", async ({ member }) => {
  const theo = await member("Theo Park");
  const page = await theo.open("/settings");
  // Nobody knows what is in such a part of a picture.
  await choose(page, "Your picture", picture(["XYZW", Buffer.from("?")]));
  const own = part(page, "Your picture");
  await expect(own.getByRole("button", { name: /^Remove me\.png/ })).toBeVisible();
  await expect(own.getByRole("button", { name: /anyway/i })).toHaveCount(0);
  await choose(page, "Your picture", {
    name: "me.tif",
    mimeType: "image/tiff",
    buffer: Buffer.concat([Buffer.from("II*\0"), Buffer.alloc(60)]),
  });
  await expect(own.getByRole("button", { name: /^Remove me\.tif/ })).toBeVisible();
  expect((await person(theo, theo.user)).avatar).toBeNull();
  // A good one takes its place.
  await choose(page, "Your picture", picture());
  await expect.poll(async () => (await person(theo, theo.user)).avatar).toBeTruthy();
});

test("a picture that doesn't load leaves the generated one", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const mine = await theo.open("/settings");
  await choose(mine, "Your picture", picture());
  await expect.poll(async () => (await person(theo, theo.user)).avatar).toBeTruthy();
  await owner.context.route("**/v2/attachments/content/**", (route) => route.abort());
  const page = await owner.open(`/people/${theo.user}`);
  await expect(face(page).locator("svg path").first()).toBeAttached();
  await expect(face(page).locator("img")).toHaveCount(0);
  // It gets another try with the next connection.
  await owner.context.unrouteAll({ behavior: "wait" });
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await stage(owner.context, "outage", { on: false });
  await expect(face(page).locator("img")).toBeVisible({ timeout: 30_000 });
});

test("the logo is there before anybody signs in", async ({ owner, page: outside }) => {
  const page = await owner.open("/admin/workspace");
  const icon = view(page).locator(".avatar.square").first();
  await expect(icon.locator("svg path").first()).toBeAttached();
  const drawn = await icon.innerHTML();
  await part(page, "Logo").getByRole("button", { name: "Draw another icon" }).click();
  await expect.poll(() => icon.innerHTML()).not.toBe(drawn);
  await outside.goto("/");
  const welcome = outside.locator(".workspace .avatar");
  await expect(outside.getByText("Ridgeline", { exact: true })).toBeVisible();
  await expect(welcome.locator("svg path").first()).toBeAttached();
  try {
    await choose(page, "Logo", noted());
    await expect(icon.locator("img")).toBeVisible();
    await outside.reload();
    const image = welcome.locator("img");
    await expect.poll(() => image.evaluate((one) => one.naturalWidth)).toBeGreaterThan(0);
    const logo = await (await outside.request.get(`${SITE}/v2/workspace/logo`)).body();
    expect(logo.includes(PLACE)).toBe(false);
  } finally {
    await owner.run("attachments.setLogo", { attachment: null });
  }
  await expect(icon.locator("img")).toHaveCount(0);
});

test("the list of people has a picture for everybody", async ({ owner, member }) => {
  await member("Theo Park");
  const page = await owner.open("/people");
  await expect(heading(page)).toHaveText("People");
  const rows = view(page).getByRole("listitem").filter({ has: page.locator(".avatar") });
  await expect(rows.first().locator("svg path").first()).toBeAttached();
  // Each has their own.
  const [first, second] = [rows.nth(0), rows.nth(1)];
  await expect(second.locator("svg path").first()).toBeAttached();
  expect(await first.locator(".avatar").innerHTML()).not.toBe(
    await second.locator(".avatar").innerHTML(),
  );
});

test.describe("without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("a picture has its place before the part that draws it is here", async ({
    owner,
    member,
  }) => {
    const theo = await member("Theo Park");
    await stage(owner.context, "lose", { file: "part-faces" });
    const page = await owner.open(`/people/${theo.user}`);
    await expect(heading(page)).toHaveText("Theo Park");
    await expect(face(page)).toBeAttached();
    const before = await face(page).boundingBox();
    expect([before.width, before.height]).toEqual([64, 64]);
    await expect(face(page).locator("svg")).toHaveCount(0);
    // Nobody has to try again by hand.
    await stage(owner.context, "lose");
    await expect(face(page).locator("svg path").first()).toBeAttached({ timeout: 30_000 });
    expect(await face(page).boundingBox()).toEqual(before);
  });
});
