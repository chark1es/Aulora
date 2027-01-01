// Ways in, ways out, and the log of all that.
import {
  OWNER,
  PASSWORD,
  Person,
  authenticator,
  expect,
  heading,
  stage,
  test,
  view,
} from "./people.mjs";

const field = (page, name) => view(page).getByRole("textbox", { name, exact: true });
const press = (page, name) => view(page).getByRole("button", { name, exact: true }).click();
const pick = (page, name, label) =>
  view(page).getByRole("combobox", { name, exact: true }).selectOption({ label });
const line = (page, text) => view(page).getByRole("listitem").filter({ hasText: text });
/** What someone reads next to a new number: no two tests make the same. */
const unique = (name) => `${name}-${Date.now().toString(36)}`;

test("a code of one's own lets in as many people as someone says", async ({ owner }) => {
  const page = await owner.open("/admin/invites");
  await pick(page, "Who can join with it", "Everyone with a code of my own");
  await field(page, "The code").fill("no spaces");
  await press(page, "Make an invite");
  await expect(view(page).getByText(/^Use only letters, digits/)).toBeVisible();
  const code = unique("summer");
  await field(page, "The code").fill(code);
  await field(page, "How many people can use it").fill("3");
  await field(page, "Note").fill("For the trail crew");
  await press(page, "Make an invite");
  const dialog = page.getByRole("dialog");
  await expect(dialog.locator("pre").first()).toHaveText(code);
  await dialog.getByRole("button", { name: "Close" }).click();
  const row = line(page, "“For the trail crew”").first();
  await expect(row).toContainText("used 0 of 3 times");

  // Somebody else revokes it, and the list follows.
  const { items } = await owner.ask("access.invites", { before: null });
  const invite = items.find((one) => one.note === "For the trail crew" && one.status === "active");
  expect(invite.maxUses).toBe(3);
  await owner.run("access.revoke_invite", { invite: invite.id });
  // It let nobody in any more, so it isn't among the active ones.
  await expect(line(page, "“For the trail crew”")).toHaveCount(0);
  await pick(page, "Which ones", "Ended");
  await expect(row).toContainText(/revoked/i);
  await pick(page, "Which ones", "All");
  await expect(row).toContainText(/revoked/i);
});

test("an address that needs no invite says why it is there", async ({ owner }) => {
  const page = await owner.open("/admin/invites");
  const pattern = `${unique("partner")}@example.org`;
  await field(page, "Address or domain").fill(pattern);
  await field(page, "Why it is here").fill("Builds the huts with us");
  await press(page, "Add");
  await expect(line(page, pattern)).toContainText("Builds the huts with us");
  await expect(field(page, "Why it is here")).toHaveValue("");
  const all = await owner.ask("access.allowlist");
  expect(all.find((one) => one.pattern === pattern).note).toBe("Builds the huts with us");
  await press(page, `Remove ${pattern}`);
  await expect(line(page, pattern)).toHaveCount(0);
});

test("two browsers never overwrite each other's note without a word", async ({
  owner,
  member,
  browser,
  contextOptions,
}) => {
  const theo = await member(unique("Theo"));
  const second = new Person(await browser.newContext(contextOptions));
  await second.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
  /** Opens their page, and waits until it knows that there is no note. */
  const begin = async (person) => {
    const answer = person.context.waitForEvent("response", (one) =>
      one.url().endsWith("/v2/query/people.note"),
    );
    const opened = await person.open(`/people/${theo.user}`);
    await (await answer).finished();
    return opened;
  };
  const page = await begin(owner);
  const other = await begin(second);
  const kept = async () =>
    (await owner.ask("people.note", { about: theo.user }))?.body ?? null;
  const save = async (one, words) => {
    await field(one, "Your private note").fill(words);
    await press(one, "Save the note");
  };
  const theirs = (one) => view(one).getByText(/^Your saved note says this/);

  // Both begin without a note. The second one hears of the first one's words while it writes.
  const own = (one) => field(one, "Your private note");
  await own(other).fill("Moves in May");
  await save(page, "Knows the huts");
  await expect.poll(kept).toBe("Knows the huts");
  await expect(theirs(other)).toBeVisible();
  await expect(view(other).getByText("Knows the huts", { exact: true })).toBeVisible();
  await expect(own(other)).toHaveValue("Moves in May");
  await press(other, "Use that instead");
  await expect(own(other)).toHaveValue("Knows the huts");
  await expect(theirs(other)).toHaveCount(0);

  // Whoever writes nothing sees what the other one has saved.
  await save(other, "Knows the huts, and moves in May");
  await expect.poll(kept).toBe("Knows the huts, and moves in May");
  await expect(own(page)).toHaveValue("Knows the huts, and moves in May");
  // Whoever has seen the other words can replace them.
  await own(page).fill("Has the key");
  await save(other, "Has the key of the boat");
  await expect(theirs(page)).toBeVisible();
  expect(await kept()).toBe("Has the key of the boat");
  await press(page, "Save the note");
  await expect.poll(kept).toBe("Has the key");
  await expect(theirs(page)).toHaveCount(0);

  // A note that was removed meanwhile doesn't come back unasked.
  await expect(own(other)).toHaveValue("Has the key");
  await own(other).fill("Has a boat");
  await save(page, "");
  await expect.poll(kept).toBe(null);
  await expect(view(other).getByText(/^You removed this note on another device/)).toBeVisible();
  await expect(own(other)).toHaveValue("Has a boat");
  expect(await kept()).toBe(null);
  await press(other, "Save the note");
  await expect.poll(kept).toBe("Has a boat");
  await second.context.close();
});

test("what is typed while a note is being saved can be saved right after it", async ({
  owner,
  member,
}) => {
  const theo = await member(unique("Theo"));
  const known = owner.context.waitForEvent("response", (one) =>
    one.url().endsWith("/v2/query/people.note"),
  );
  const page = await owner.open(`/people/${theo.user}`);
  await (await known).finished();
  const kept = async () => (await owner.ask("people.note", { about: theo.user }))?.body ?? null;
  // The first one is still on its way to the server when the second one is saved.
  await stage(owner.context, "slow", { ms: 2_000 });
  for (const words of ["Has the key", "Has a boat"]) {
    await field(page, "Your private note").fill(words);
    await press(page, "Save the note");
  }
  // They go on writing, and haven't saved that.
  await field(page, "Your private note").fill("Has a boat and");
  await stage(owner.context, "slow");
  await expect.poll(kept, { timeout: 20_000 }).toBe("Has a boat");
  await expect(view(page).getByText(/^Your saved note says this/)).toHaveCount(0);
  await expect(field(page, "Your private note")).toHaveValue("Has a boat and");
});

test("someone is banned for a week with a reason, and the log says so", async ({
  owner,
  member,
}) => {
  const theo = await member(unique("Theo"));
  const page = await owner.open(`/people/${theo.user}`);
  await press(page, "Ban");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("combobox", { name: "For how long" }).selectOption({ label: "A week" });
  await dialog.getByRole("textbox", { name: "Reason" }).fill("Keeps moving the signs");
  await dialog.getByRole("button", { name: "Ban", exact: true }).click();
  await expect(heading(page)).toHaveText("People");
  const { items } = await owner.ask("access.bans", { before: null });
  const ban = items.find((one) => one.user === theo.user);
  expect(ban.expiresAt - ban.at).toBe(7 * 24 * 60 * 60 * 1000);

  await page.goto("/admin/bans");
  const row = line(page, "“Keeps moving the signs”").first();
  await expect(row).toContainText("until");

  await page.goto("/admin/audit");
  await pick(page, "About", "People");
  const entry = line(page, "Banned someone").first();
  await expect(entry).toContainText(OWNER.name);
  await expect(entry).toContainText("Reason: “Keeps moving the signs”");
  await expect(entry).toContainText("Until: ");

  await page.goto("/admin/bans");
  await row.getByRole("button", { name: /^Lift the ban/ }).click();
  await expect(view(page).getByText("“Keeps moving the signs”")).toHaveCount(0);
});

test("a ban stays when the account is deleted, and can still be lifted", async ({
  owner,
  member,
}) => {
  const theo = await member(unique("Theo"));
  const reason = unique("Sells tents");
  await owner.run("access.ban", { user: theo.user, reason });
  await theo.run("identity.delete_account");
  const page = await owner.open("/admin/bans");
  const row = line(page, reason);
  await expect(row).toContainText("A deleted account");
  await expect(row).not.toContainText("Theo");
  await row.getByRole("button", { name: "Lift the ban: A deleted account" }).click();
  await expect(row).toHaveCount(0);
});

test("the log is searched by group, person and day", async ({ owner }) => {
  const role = unique("mapmaker");
  await owner.run("access.create_role", { name: role, permissions: "0" });
  const page = await owner.open("/admin/audit");
  await expect(line(page, `Name: “${role}”`).first()).toBeVisible();
  await pick(page, "About", "Webhooks");
  await expect(view(page).getByText(`Name: “${role}”`)).toHaveCount(0);
  await pick(page, "About", "Roles");
  await expect(line(page, `Name: “${role}”`).first()).toBeVisible();
  await field(page, "Done by").fill(OWNER.name.slice(0, 4));
  await view(page).getByRole("button", { name: OWNER.name }).first().click();
  await expect(view(page).getByText(/^Only what .* did/)).toBeVisible();
  await expect(line(page, `Name: “${role}”`).first()).toBeVisible();
  // Nothing has happened after a day in the future.
  await view(page).getByLabel("From", { exact: true }).fill("2099-01-01");
  await expect(view(page).getByText("Nothing like that is in the log.")).toBeVisible();
});

test("an owner decides how long the log is kept", async ({ owner }) => {
  const { auditDays } = await owner.ask("access.settings");
  const page = await owner.open("/admin/audit");
  try {
    const days = field(page, "Days");
    await days.fill("many");
    await days.press("Enter");
    await expect(view(page).getByText(/^Enter a number of days/)).toBeVisible();
    await days.fill("400");
    await days.press("Enter");
    await expect.poll(async () => (await owner.ask("access.settings")).auditDays).toBe(400);
  } finally {
    await owner.run("access.update_settings", { auditDays: auditDays ?? 0 });
  }
});

test("someone is kept out of a channel, and let in again", async ({ owner, member, newChannel }) => {
  const channel = await newChannel("workshop");
  const [theo, nina] = [await member(unique("Theo")), await member(unique("Nina"))];
  const names = await owner.ask("people.by_id", { users: [theo.user, nina.user] });
  const called = (user) => names.find((one) => one.user === user).name;
  const name = called(theo.user);
  const theirs = await theo.open(`/chat/${channel}`);
  await expect(heading(theirs)).toHaveText(/^workshop/);

  const page = await owner.open(`/chat/${channel}`);
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  // Meanwhile somebody else keeps another person out. Both stay out.
  await owner.run("access.block_users", { channel, block: [nina.user], unblock: [] });
  await dialog.getByRole("textbox", { name: "Keep someone out" }).fill(name);
  await dialog.getByRole("button", { name, exact: true }).click();
  await expect(heading(theirs)).not.toHaveText(/^workshop/);
  const out = async () => {
    const scope = { type: "channel", id: channel };
    const all = await owner.ask("access.overrides", { scope });
    return all.length;
  };
  await expect.poll(out).toBe(2);
  // Two quick clicks: the second one doesn't undo the first.
  for (const user of [theo.user, nina.user]) {
    await dialog.getByRole("button", { name: `Let them in again: ${called(user)}` }).click();
  }
  await expect.poll(out).toBe(0);
});

test("who is kept out follows their exception", async ({ owner, member, newChannel }) => {
  const channel = await newChannel("loft");
  const [theo, nina] = [await member(unique("Theo")), await member(unique("Nina"))];
  const names = await owner.ask("people.by_id", { users: [theo.user, nina.user] });
  const called = (user) => names.find((one) => one.user === user).name;
  await owner.run("access.block_users", { channel, block: [theo.user], unblock: [] });
  const page = await owner.open(`/chat/${channel}`);
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  const back = (user) => dialog.getByRole("button", { name: `Let them in again: ${called(user)}` });
  await expect(back(theo.user)).toBeVisible();

  // Taken back below, it is gone above too.
  const exceptions = dialog.getByRole("region", { name: "Exceptions" });
  const own = exceptions.getByRole("listitem").filter({ hasText: called(theo.user) });
  await own.getByRole("button", { name: "Change" }).click();
  await exceptions
    .getByRole("combobox", { name: "See channels" })
    .selectOption({ label: "As elsewhere" });
  await exceptions.getByRole("button", { name: "Save this exception" }).click();
  await expect(back(theo.user)).toHaveCount(0);
  await expect(dialog.getByText("Nobody.", { exact: true })).toBeVisible();

  // And what another manager does shows in both.
  await owner.run("access.block_users", { channel, block: [nina.user], unblock: [] });
  await expect(back(nina.user)).toBeVisible();
  await expect(exceptions.getByRole("listitem").filter({ hasText: called(nina.user) })).toBeVisible();
});

test("the reason for a right is a role or an exception", async ({ owner, member, newChannel }) => {
  const channel = await newChannel("archive");
  const theo = await member("Theo Park");
  // Bit 20 is `PinMessages`.
  const role = await owner.run("access.create_role", {
    name: "librarian",
    permissions: String(1 << 20),
  });
  await owner.run("access.assign_role", { user: theo.user, role });
  const page = await owner.open(`/people/${theo.user}`);
  await press(page, "What they may do, and why");
  const dialog = page.getByRole("dialog");
  const pins = dialog.getByRole("listitem").filter({ hasText: "Pin messages" });
  await expect(pins).toContainText("Pin messages: Yes");
  await expect(pins).toContainText("From the role librarian.");
  // It is gone while they look.
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(pins).toContainText("Pin messages: No");
  await owner.run("access.block_users", { channel, block: [theo.user], unblock: [] });
  const { name } = await owner.ask("access.channel", { channel });
  await dialog.getByRole("combobox", { name: "Where" }).selectOption({ label: name });
  await expect(dialog.getByText(/^They can't see this channel/)).toBeVisible();
});

test("an owner helps someone who lost their second factor", async ({ owner, member }) => {
  const nora = await member("Nora Finch");
  const { secret } = await nora.post("/v2/auth/factor/enroll", {});
  await nora.post("/v2/auth/factor/enable", { code: authenticator(secret) });
  const signIn = () => nora.post("/v2/auth/sign-in", { email: nora.email, password: PASSWORD });
  const page = await owner.open(`/people/${nora.user}`);
  await press(page, "They lost their second factor");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Remove it" }).click();
  // It asks who they are if they signed in a while ago.
  const proof = page.getByLabel("Password", { exact: true });
  const done = page.getByText("They can sign in with their password now");
  await expect(proof.or(done)).toBeVisible();
  if (await proof.isVisible()) {
    await proof.fill(PASSWORD);
    await proof.press("Enter");
  }
  await expect(done).toBeVisible();
  expect((await signIn()).user).toBe(nora.user);
});

test("the page for signing in says which workspace it is", async ({ owner, page }) => {
  const name = "Ridgeline";
  await page.goto("/");
  await expect(page.getByText(name, { exact: true })).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Email" })).toBeVisible();
  // Without that answer it still signs people in.
  await stage(owner.context, "hold", { path: "/v2/setup" });
  await page.reload();
  await expect(page.getByRole("textbox", { name: "Email" })).toBeVisible();
  await stage(owner.context, "hold");
  await expect(page.getByText(name, { exact: true })).toBeVisible();
});
