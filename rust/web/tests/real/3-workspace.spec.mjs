// People, roles, channels and invites, by the rights that the server gives.
import {
  CODE,
  PASSWORD,
  Person,
  SITE,
  expect,
  fresh,
  heading,
  mailed,
  phone,
  test,
  titled,
  view,
} from "./people.mjs";
import { watch } from "../support.mjs";

test("a new channel is made, renamed and archived in the client", async ({ owner }) => {
  const page = await owner.open("/chat");
  const list = phone() ? view(page) : page;
  await list.getByRole("button", { name: "New channel" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name" }).fill("switchbacks");
  await dialog.getByRole("textbox", { name: /^Topic/ }).fill("Above the lake");
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(heading(page)).toHaveText("switchbacks");
  await expect(view(page).getByText("Above the lake")).toBeVisible();
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  await dialog.getByRole("textbox", { name: "Name" }).fill("hairpins");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(heading(page)).toHaveText("hairpins");
});

test("someone without rights finds no administration", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await theo.open("/people");
  const rail = page.getByRole("navigation", { name: "Aulora" });
  await expect(rail.getByRole("link", { name: "Chat" })).toBeVisible();
  await expect(rail.getByRole("link", { name: "Admin" })).toHaveCount(0);
  await page.goto("/admin/roles");
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
  // The right arrives while the page is open. Bit 2 is `ManageRoles`.
  const role = await owner.run("access.create_role", { name: "keeper", permissions: String(1 << 2) });
  await owner.run("access.assign_role", { user: theo.user, role });
  await expect(rail.getByRole("link", { name: "Admin" })).toBeVisible();
  await expect(view(page).getByRole("heading", { name: "Roles", level: 2 })).toBeVisible();
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
});

test("the rail has icons, and says what they mean", async ({ owner }) => {
  const page = await owner.open("/chat");
  const rail = page.getByRole("navigation", { name: "Aulora" });
  const people = rail.getByRole("link", { name: "People" });
  // The drawing is in the page itself, and this icon has found it.
  const drawn = await people.locator("svg.icon use").evaluate((one) => one.getBBox().width);
  expect(drawn).toBeGreaterThan(8);
  if (phone()) return expect(people.getByText("People")).toBeVisible();
  const tip = page.locator(".tip");
  await expect(tip).toBeHidden();
  await people.hover();
  await expect(tip).toHaveText("People");
  await expect(tip).toBeVisible();
  // It can be reached with the mouse, and Escape takes it away.
  await tip.hover();
  await page.keyboard.press("Escape");
  await expect(tip).toBeHidden();
  // The mouse still rests where the tip comes up again, and nobody moves it.
  await people.focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  await expect(tip).toHaveText("People");
  // The mouse is somewhere else. What the focus brought stays all the same.
  await page.mouse.move(700, 500);
  await page.mouse.move(720, 520);
  await page.waitForTimeout(400);
  await expect(tip).toHaveText("People");
  await page.keyboard.press("Tab");
  await expect(tip).not.toHaveText("People");
});

test("other servers are links", async ({ owner }) => {
  const saved = [
    { address: SITE, name: "Ridgeline" },
    { address: "https://north.example.test", name: "North Bay" },
    { address: "javascript:alert(1)", name: "Trap" },
    { address: "https://not an address", name: "Nowhere" },
  ];
  await owner.context.addInitScript(({ saved, site }) => {
    // A new tab begins with an empty page, which has no storage.
    if (location.origin !== site) return;
    if (!localStorage.getItem("aulora.servers")) {
      localStorage.setItem("aulora.servers", JSON.stringify(saved));
    }
  }, { saved, site: SITE });
  const page = await owner.open("/settings/servers");
  const asked = [];
  page.on("request", (one) => asked.push(new URL(one.url()).hostname));
  const list = view(page).getByRole("list", { name: "Other servers" });
  await expect(list.getByRole("link")).toHaveText(["North Bay"]);
  const rail = page.getByRole("navigation", { name: "Aulora" }).getByRole("list", { name: "Servers" });
  if (!phone()) {
    await expect(rail.getByRole("link", { name: "North Bay" })).toHaveText("NB");
    await expect(rail.getByRole("link", { name: /, this server$/ })).toHaveAttribute("href", "/");
  }
  const form = view(page).getByRole("region", { name: "Other servers" });
  const address = form.getByRole("textbox", { name: "Address of the server" });
  for (const bad of ["not an address", "a b.example.org"]) {
    await address.fill(bad);
    await form.getByRole("button", { name: "Add server" }).click();
    await expect(form.getByRole("alert")).toContainText("isn't a server address");
    // Adding one empties the field.
    await expect(address).toHaveValue(bad);
    await expect(list.getByRole("link")).toHaveText(["North Bay"]);
  }
  await address.fill("trail.example.test/chat");
  await form.getByRole("textbox", { name: "What you call it" }).fill("Open Trail");
  await form.getByRole("button", { name: "Add server" }).click();
  await expect(list.getByRole("link", { name: "Open Trail" })).toHaveAttribute(
    "href",
    "https://trail.example.test",
  );
  await form.getByRole("button", { name: "Change North Bay" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove from the list" }).click();
  await expect(list.getByRole("link")).toHaveText(["Open Trail"]);
  // The old list isn't taken over again.
  await page.reload();
  await expect(list.getByRole("link")).toHaveText(["Open Trail"]);
  expect(asked.filter((host) => host !== "localhost")).toEqual([]);
});

test("the settings are in groups, each with an address", async ({ owner }) => {
  const page = await owner.open("/settings");
  const groups = view(page).getByRole("navigation", { name: "Settings" });
  await expect(groups.getByRole("link", { name: "Your account" })).toHaveAttribute(
    "aria-current",
    "page",
  );
  await groups.getByRole("link", { name: "Appearance" }).click();
  await expect(page).toHaveURL(/\/settings\/appearance$/);
  await expect(heading(page)).toHaveText("Appearance");
  await expect(page).toHaveTitle(titled("Appearance"));
  await expect(view(page).getByRole("radio", { name: "Light" })).toBeVisible();
  await page.goBack();
  await expect(view(page).getByRole("textbox", { name: "Name", exact: true })).toBeVisible();
  await page.goto("/settings/nothing");
  await expect(view(page).getByText("There are no such settings.")).toBeVisible();
});

test("a box shows what is true again after a refusal", async ({ owner }) => {
  let refuses = true;
  await owner.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    page.onMessage((text) => {
      const { type, name, op } = JSON.parse(text);
      if (!refuses || type !== "command" || name !== "access.update_settings") {
        return server.send(text);
      }
      const error = { code: "denied", message: "Not today." };
      page.send(JSON.stringify({ type: "failed", op, error }));
    });
  });
  const page = await owner.open("/admin/workspace");
  const box = view(page).getByRole("checkbox", { name: "Only people with an invite can join" });
  await expect(box).toBeVisible();
  const before = await box.isChecked();
  await box.click();
  await expect(page.getByText("Not today.")).toBeVisible();
  await expect(box).toBeChecked({ checked: before });
  refuses = false;
  await box.click();
  await expect(box).toBeChecked({ checked: !before });
  const now = async () => (await owner.ask("access.settings", {})).inviteOnly;
  await expect.poll(now).toBe(!before);
  await owner.run("access.update_settings", { inviteOnly: before });
});

test("a box that somebody else sets back at once shows it", async ({ owner, member }) => {
  // The server answers the one who gives a role after three seconds, and says nothing else to
  // them meanwhile. So this page hears of both changes together.
  const theo = await member("Theo Park");
  const held = async () => {
    const [found] = await owner.ask("access.members_by_id", { users: [theo.user] });
    return found.roles.length;
  };
  const role = await owner.run("access.create_role", { name: "Pathfinders", permissions: "0" });
  const page = await owner.open(`/people/${theo.user}`);
  const box = view(page).getByRole("checkbox", { name: "Pathfinders" });
  await expect(box).not.toBeChecked();
  await box.focus();
  await page.keyboard.press("Space");
  await expect.poll(held).toBe(1);
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(box).not.toBeChecked();
  expect(await held()).toBe(0);
});

test("the page of the workspace follows what another owner changes", async ({ owner }) => {
  const page = await owner.open("/admin/workspace");
  const invites = view(page).getByRole("checkbox", { name: "Only people with an invite can join" });
  await expect(invites).toBeVisible();
  const before = await invites.isChecked();
  await owner.run("access.update_settings", { inviteOnly: !before });
  await expect(invites).toBeChecked({ checked: !before });
  await owner.run("access.update_settings", { inviteOnly: before });
  await expect(invites).toBeChecked({ checked: before });
});

test("a role is made and given to someone", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/admin/roles");
  await view(page).getByRole("textbox", { name: "New role" }).fill("Scouts");
  await view(page).getByRole("button", { name: "Add" }).click();
  await view(page).getByRole("button", { name: "Change Scouts" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("checkbox", { name: "Pin messages" }).check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  await page.goto(`/people/${theo.user}`);
  await expect(heading(page)).toHaveText("Theo Park");
  await view(page).getByRole("checkbox", { name: "Scouts" }).check();
  await expect.poll(async () => {
    const [found] = await owner.ask("access.members_by_id", { users: [theo.user] });
    return found.roles.length;
  }).toBe(1);
  await expect(view(page).getByRole("checkbox", { name: "Scouts" })).toBeChecked();
});

test("two people who change a role or a channel don't undo each other", async ({ owner, newChannel }) => {
  const OTHERS = "Somebody else has changed this meanwhile.";
  const name = `Guides ${Date.now().toString(36)}`;
  // `AttachFiles`.
  const attach = 1n << 15n;
  const role = await owner.run("access.create_role", { name, permissions: "0" });
  const page = await owner.open("/admin/roles");
  const dialog = page.getByRole("dialog");
  const box = (label) => dialog.getByRole("checkbox", { name: label, exact: true });
  await view(page).getByRole("button", { name: `Change ${name}` }).click();
  await dialog.getByRole("textbox", { name: "Name", exact: true }).fill(`${name} of the ridge`);
  await box("Pin messages").check();
  // The other one changes a color, a box and a right.
  await owner.run("access.update_role", { role, color: "#1d4ed8", hoisted: true });
  await owner.run("access.set_role_permissions", { role, permissions: String(attach) });
  await expect(box("Shown as a group of its own")).toBeChecked();
  await expect(box("Has a color")).toBeChecked();
  const others = dialog.getByRole("group", { name: "Rights" }).getByRole("checkbox", { checked: true });
  await expect(others).toHaveCount(2);
  await expect(box("Pin messages")).toBeChecked();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await view(page).getByRole("button", { name: `Change ${name} of the ridge` }).click();
  await expect(box("Shown as a group of its own")).toBeChecked();
  await expect(dialog.getByLabel("Color", { exact: true })).toHaveValue("#1d4ed8");
  await expect(others).toHaveCount(2);
  await owner.run("access.delete_role", { role });

  const channel = await newChannel("shared");
  await page.goto(`/chat/${channel}`);
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  const called = dialog.getByRole("textbox", { name: "Name", exact: true });
  const topic = dialog.getByRole("textbox", { name: "Topic", exact: true });
  await called.fill("our-paths");
  await owner.run("access.update_channel", { channel, topic: "Above the lake" });
  await expect(topic).toHaveValue("Above the lake");
  await expect(called).toHaveValue("our-paths");
  // Both write a name now.
  await owner.run("access.update_channel", { channel, name: "their-paths" });
  await expect(dialog.getByText(OTHERS)).toBeVisible();
  await expect(called).toHaveValue("our-paths");
  await dialog.getByRole("button", { name: "Keep mine" }).click();
  await dialog.getByRole("button", { name: "Save", exact: true }).first().click();
  await expect(heading(page)).toHaveText("our-paths");
  const now = await owner.ask("access.channel", { channel });
  expect([now.name, now.topic]).toEqual(["our-paths", "Above the lake"]);
});

test("a conversation starts from a person's page", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open(`/people/${theo.user}`);
  await view(page).getByRole("button", { name: "Message" }).click();
  await expect(heading(page)).toHaveText("Theo Park");
  await expect(page).toHaveURL(/\/chat\//);
});

test.describe("without a service worker", () => {
  // It would ask by itself, and the test couldn't hold the answer.
  test.use({ serviceWorkers: "block" });

  test("a conversation that begins while the others load stays", async ({ owner, member }) => {
    const [theo, ivy] = [await member("Theo Lake"), await member("Ivy Lake")];
    await owner.run("access.open_direct", { users: [ivy.user] });
    // As with more conversations than come at once.
    await owner.context.routeWebSocket(/\/v2\/sync$/, (page) => {
      page.connectToServer().onMessage((text) => {
        const frame = JSON.parse(text);
        const isOwn = frame.type === "snapshot" && frame.stream?.startsWith("user:");
        if (!isOwn) return page.send(text);
        Object.assign(frame.data, { directs: [], more: true });
        page.send(JSON.stringify(frame));
      });
    });
    let release;
    const gate = new Promise((open) => (release = open));
    let asked = false;
    await owner.context.route("**/v2/query/access.directs", async (route) => {
      const response = await route.fetch();
      asked = true;
      await gate;
      await route.fulfill({ response });
    });
    const page = await owner.open("/chat");
    await expect.poll(() => asked).toBe(true);
    const list = page.getByRole("list", { name: "Conversations" });
    const id = await theo.run("access.open_direct", { users: [owner.user] });
    await theo.say(id, "Are you there?");
    await expect(list.getByRole("link", { name: /Theo Lake/ })).toBeVisible();
    release();
    // The others are here, and so is this one.
    await expect(list.getByRole("link", { name: /Ivy Lake/ })).toBeVisible();
    const begun = list.getByRole("link", { name: /Theo Lake/ });
    await expect(begun).toBeVisible();
    // It is read, or it would wait for the owner in every test after this one.
    await begun.click();
    await expect(view(page).getByText("Are you there?")).toBeVisible();
    const unread = async () => (await owner.ask("chat.unread", { channels: [id] }))[0].unread;
    await expect.poll(unread).toBe(0);
    await owner.context.unrouteAll({ behavior: "wait" });
  });

  test("a list that comes after a removal brings nothing back", async ({
    owner,
    member,
    newChannel,
  }) => {
    const theo = await member("Theo Marsh");
    await newChannel("marsh");
    await owner.run("access.open_direct", { users: [theo.user] });
    await theo.context.routeWebSocket(/\/v2\/sync$/, (page) => {
      page.connectToServer().onMessage((text) => {
        const frame = JSON.parse(text);
        const isOwn = frame.stream?.startsWith("user:");
        // This would bring the conversation in the right way, and hide where it is from.
        if (isOwn && frame.type === "event" && frame.kind === "own") return;
        if (isOwn && frame.type === "snapshot") {
          Object.assign(frame.data, { directs: [], more: true });
        }
        page.send(JSON.stringify(frame));
      });
    });
    let release;
    const gate = new Promise((open) => (release = open));
    let asked = false;
    await theo.context.route("**/v2/query/access.directs", async (route) => {
      const response = await route.fetch();
      asked = true;
      await gate;
      await route.fulfill({ response });
    });
    const page = await theo.open("/chat");
    await expect.poll(() => asked).toBe(true);
    await owner.run("access.kick", { user: theo.user });
    await expect(heading(page)).toHaveText("Join Ridgeline");
    const late = page.waitForResponse("**/v2/query/access.directs");
    release();
    await late;
    await view(page).getByRole("button", { name: "Join" }).click();
    await expect(heading(page)).toHaveText("Chat");
    // The channels are here, and nothing has told of the conversation yet.
    await expect(page.getByRole("link", { name: /^marsh-/ })).toBeVisible();
    const list = page.getByRole("list", { name: "Conversations" });
    await expect(list.getByRole("link", { name: /Mira Solen/ })).toHaveCount(0);
    await theo.context.unrouteAll({ behavior: "wait" });
  });

  test("what is hidden while the rest loads stays hidden", async ({ member, newChannel }) => {
    const theo = await member("Theo Lake");
    const [early, late] = [await newChannel("early"), await newChannel("late")];
    await theo.run("access.hide_channel", { channel: early, hidden: true });
    // As with more hidden channels than come at once.
    await theo.context.routeWebSocket(/\/v2\/sync$/, (page) => {
      page.connectToServer().onMessage((text) => {
        const frame = JSON.parse(text);
        const isOwn = frame.type === "snapshot" && frame.stream?.startsWith("user:");
        if (!isOwn) return page.send(text);
        Object.assign(frame.data, { preferences: [], morePreferences: true });
        page.send(JSON.stringify(frame));
      });
    });
    let release;
    const gate = new Promise((open) => (release = open));
    let asked = false;
    await theo.context.route("**/v2/query/access.preferences", async (route) => {
      const response = await route.fetch();
      asked = true;
      await gate;
      await route.fulfill({ response });
    });
    const page = await theo.open("/chat");
    await expect.poll(() => asked).toBe(true);
    // The page has the list a second time, for the other width.
    const hidden = page.locator("details").filter({ hasText: "Hidden and archived", visible: true });
    const isHidden = (id) => hidden.locator(`[data-channel="${id}"]`);
    await theo.run("access.hide_channel", { channel: late, hidden: true });
    await expect(isHidden(late)).toHaveCount(1);
    await expect(isHidden(early)).toHaveCount(0);
    release();
    await expect(isHidden(early)).toHaveCount(1);
    await expect(isHidden(late)).toHaveCount(1);
    await theo.context.unrouteAll({ behavior: "wait" });
  });
});

test("whoever comes back finds their conversations again", async ({ owner, member }) => {
  const theo = await member("Theo Brook");
  await owner.run("access.open_direct", { users: [theo.user] });
  const page = await theo.open("/chat");
  const list = page.getByRole("list", { name: "Conversations" });
  await expect(list.getByRole("link", { name: /Mira Solen/ })).toBeVisible();
  await owner.run("access.kick", { user: theo.user });
  await expect(heading(page)).toHaveText("Join Ridgeline");
  // The same page goes on, without loading anew.
  await view(page).getByRole("button", { name: "Join" }).click();
  await expect(heading(page)).toHaveText("Chat");
  await expect(list.getByRole("link", { name: /Mira Solen/ })).toBeVisible();
});

test("an invite lets someone in, and removal shuts the door", async ({
  owner,
  browser,
  contextOptions,
  crashes,
}) => {
  const page = await owner.open("/admin/invites");
  await view(page).getByRole("button", { name: "Make an invite" }).click();
  const shown = page.getByRole("dialog");
  const link = await shown.locator("pre").innerText();
  expect(link).toMatch(/\/invite\/[0-9a-f]{48}$/);
  // It is there once.
  await shown.getByRole("button", { name: "Close" }).click();
  await expect(page.getByText(link)).toHaveCount(0);

  await owner.run("access.update_settings", { inviteOnly: true });
  const context = await browser.newContext(contextOptions);
  watch(context, crashes);
  const guest = new Person(context);
  const email = fresh("nora");
  const name = "Nora Finch";
  const { proof } = await guest.post("/v2/auth/register", { email, password: PASSWORD, name });
  const code = await mailed(context, email, CODE);
  guest.user = (await guest.post("/v2/auth/verify", { proof, code })).user;

  const theirs = await guest.open("/chat");
  await expect(heading(theirs)).toHaveText("Join Ridgeline");
  await theirs.goto(new URL(link).pathname);
  await expect(heading(theirs)).toHaveText("Invitation to Ridgeline");
  await view(theirs).getByRole("button", { name: "Join" }).click();
  await expect(heading(theirs)).toHaveText("Chat");
  await owner.run("access.kick", { user: guest.user });
  await expect(heading(theirs)).toHaveText("Join Ridgeline");
  await context.close();
  await owner.run("access.update_settings", { inviteOnly: false });
});

test("the status is set beside the channels", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const theirs = await theo.open(`/people/${owner.user}`);
  const page = await owner.open("/chat");
  const list = page.getByRole("navigation", { name: "Channels" });
  await list.getByRole("button", { name: /^Mira Solen/ }).click();
  const dialog = page.getByRole("dialog", { name: "Your status" });
  await dialog.getByRole("combobox", { name: "Status" }).selectOption({ label: "Do not disturb" });
  await dialog.getByRole("textbox", { name: "Status text" }).fill("On the ridge");
  await dialog.getByRole("button", { name: "Save the status" }).click();
  const shown = "Do not disturb · On the ridge";
  await expect(view(theirs).getByText(shown)).toBeVisible();
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(list.getByRole("button", { name: `Mira Solen ${shown}` })).toBeVisible();
  await owner.run("people.set_status", { choice: "automatic" });
  await owner.run("people.set_status_text", { text: null });
});

test("a profile says when someone was last online", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  await theo.open("/chat");
  const page = await owner.open(`/people/${theo.user}`);
  await expect(view(page).getByText("Online", { exact: true })).toBeVisible();
  await expect(view(page).getByText(/^Last online /)).toHaveCount(0);
  // Others can't tell this from having left.
  await theo.run("people.set_status", { choice: "invisible" });
  await expect(view(page).getByText("Offline", { exact: true })).toBeVisible();
  await expect(view(page).getByText(/^Last online .*\d/)).toBeVisible();
});
