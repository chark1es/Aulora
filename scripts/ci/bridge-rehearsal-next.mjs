/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the operator's own rehearsal directory. */
// Looks at the 2.0 server after the import, as the people who used the 1.x one.
// Its API is in rust/crates/api of the 2.0 branch.

import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { described, pngSize, reportIn, reportProblems, totp } from "./bridge-rehearsal-checks.mjs";
import {
  contentOf,
  file,
  load,
  mimeOf,
  must,
  Refused,
  refusal,
  save,
  WEB,
} from "./bridge-rehearsal-client.mjs";
import { BIT, PORTRAIT, RIGHTS, TEXTS, WHO } from "./bridge-rehearsal-content.mjs";
import { checkMovedLarge } from "./bridge-rehearsal-large.mjs";

const { REHEARSAL_NEXT: NEXT, REHEARSAL_API: API } = process.env;
/** The app that leads people to 2.0. Older ones only say that they are too old. */
const LAST_APP = "1.9.2";
/** A server never says whether something is hidden or missing. */
const HIDDEN = ["not_found", "denied"];

async function post(path, body, token, server = NEXT) {
  const response = await fetch(`${server}${path}`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(token === undefined ? {} : { authorization: `Bearer ${token}` }),
    },
    body: JSON.stringify(body),
  });
  const text = await response.text();
  if (!response.ok) throw new Refused(response.status, text);
  return JSON.parse(text);
}

/** `work` must be refused for one of these reasons, and not because it broke. */
async function refusedAs(codes, work, what) {
  const { status, text } = await refusal(work, what);
  const known = codes.some((code) => text.includes(`"code":"${code}"`));
  must(known, `${what} was refused with ${status}: ${text}`);
}

/** Signs in with the password of 1.x, and with the second factor if there is one. */
async function enter({ email, password, secret }) {
  const device = { name: "Rehearsal", platform: "linux" };
  const answer = await post("/v2/auth/sign-in", { email, password, device });
  if (secret === undefined) {
    must(answer.type === "session", `${email} got "${answer.type}" and no session`);
    return visitor(answer);
  }
  must(answer.type === "factor", `${email} was not asked for a second factor`);
  const { challenge } = answer;
  const code = totp(secret);
  const other = String((Number(code) + 1) % 1_000_000).padStart(6, "0");
  const wrong = () => post("/v2/auth/factor", { challenge, code: other, device });
  await refusedAs(["invalid"], wrong, "A wrong code");
  return visitor(await post("/v2/auth/factor", { challenge, code, device }));
}

function visitor({ token }) {
  return {
    query: (name, args = {}) => post(`/v2/query/${name}`, args, token),
    command(name, args) {
      const call = { op: `rehearsal-${randomUUID()}`, epoch: Date.now(), name, args };
      return post("/v2/command", call, token);
    },
  };
}

async function signInAll(state) {
  const { owner, people } = state;
  const almost = { email: owner.email, password: `${owner.password}x` };
  const wrong = () => post("/v2/auth/sign-in", almost);
  await refusedAs(["invalid"], wrong, "A wrong password");
  const [, changed, enrolled] = people;
  must(enrolled.secret !== undefined, "nobody has a second factor");
  return {
    owner: await enter(owner),
    changed: await enter(changed),
    enrolled: await enter(enrolled),
    assignee: await enter(people[WHO.assignee]),
    editor: await enter(people[WHO.editor]),
    quiet: await enter(people[WHO.quiet]),
    careful: await enter(people[WHO.careful]),
    outsider: await enter(people[WHO.outsider]),
  };
}

/** Every message of a channel outside of threads, by its ID. */
async function wholeHistory(reader, channel) {
  const found = new Map();
  let from = { type: "newest" };
  for (;;) {
    const { messages, older } = await reader.query("chat.history", { channel, from, limit: 100 });
    for (const message of messages) found.set(message.id, message);
    if (!older) return found;
    must(messages.length > 0, `the history of ${channel} says that there is more, and has none`);
    from = { type: "before", seq: Math.min(...messages.map(({ seq }) => seq)) };
  }
}

async function checkHistory(state, visitors) {
  const { general, thread } = state;
  const readers = [
    [visitors.outsider, general],
    [visitors.changed, state.private],
    [visitors.assignee, state.direct],
  ];
  const histories = [];
  for (const [reader, channel] of readers) {
    const history = await wholeHistory(reader, channel);
    for (const { id, channelId, body, threadRootId } of state.messages) {
      if (channelId !== channel || threadRootId !== null) continue;
      must(history.get(id)?.body === body, `message ${id} changed or is missing`);
    }
    histories.push(history);
  }
  const [history] = histories;
  // What the old server accepted in the seconds before it froze is here too.
  const accepted = load("load.json").filter(
    ({ kind, outcome }) => kind === "message" && outcome === "ok",
  );
  for (const { key } of accepted) must(history.has(key), `message ${key} was lost`);

  const root = history.get(thread.root);
  must(root.editedAt !== null, "the edited message doesn't say so");
  must(root.pinnedAt !== null, "the pinned message isn't pinned");
  must(root.replies?.count === 1, "the thread lost its count");
  const reactor = state.people[2].id;
  const [reaction] = root.reactions;
  must(reaction?.emoji === "🎉" && reaction.count === 1, "the reaction is gone");
  must(reaction.users.includes(reactor), "the reaction is somebody else's");
  const [own] = await visitors.enrolled.query("chat.messages", { messages: [thread.root] });
  must(own?.reactions[0]?.mine === true, "a person's own reaction isn't theirs any more");

  const opened = { thread: thread.root, from: { type: "oldest" } };
  const { replies } = await visitors.outsider.query("chat.thread", opened);
  const reply = replies.messages.find(({ id }) => id === thread.reply);
  must(reply?.body === "Thread reply", "the thread reply changed or is missing");
  const quote = history.get(thread.quote).replyTo;
  must(quote?.id === thread.root, "the quote leads elsewhere");
  must(quote.excerpt === "Thread root, edited", "the quote shows another text");
  const pins = await visitors.outsider.query("chat.pins", { channel: general });
  const pinned = pins.items.map(({ id }) => id);
  must(pinned.length === 1 && pinned[0] === thread.root, "the pins aren't the same");
  console.log(`${history.size} messages read, with thread, quote, reaction, edit and pin`);
  return history;
}

async function download(reader, id, what) {
  const [view] = await reader.query("attachments.get", { ids: [id] });
  must(view !== undefined, `${what} is missing or hidden`);
  const response = await fetch(`${NEXT}${view.url}`);
  must(response.ok, `${what} answered ${response.status}`);
  return { view, bytes: Buffer.from(await response.arrayBuffer()) };
}

/** Compares each file with the bytes that were uploaded, as somebody who didn't upload it. */
async function checkFiles(state, { outsider }, history) {
  const files = [...state.files, state.board.file];
  for (const { id, name } of files) {
    const { view, bytes } = await download(outsider, id, `file ${name}`);
    must(view.name === name, `file ${name} is called ${view.name}`);
    must(bytes.equals(contentOf(name)), `file ${name} has other bytes`);
    must(view.mime === mimeOf(name), `file ${name} is now ${view.mime}`);
  }
  for (const { id, name } of state.files) {
    const holder = [...history.values()].find(({ attachments }) => attachments.includes(id));
    must(holder?.body === `File ${name}`, `file ${name} isn't at its message`);
  }
  console.log(`${files.length} files have the same bytes`);
}

async function checkBans(state, { owner }) {
  const { people, general } = state;
  const expelled = people.find(({ email }) => email === state.expelled);
  const paused = people[people.indexOf(expelled) + 1];
  const { items } = await owner.query("access.bans", { before: null });
  const ban = (person) => items.find(({ user }) => user === person.id);
  must(items.length === 2, `expected 2 bans, found ${items.length}`);
  must(ban(expelled)?.reason === "Synthetic ban", "the ban lost its reason");
  must(ban(expelled).expiresAt === null, "the permanent ban ends");
  must(ban(paused)?.expiresAt > Date.now(), "the temporary ban has no end");
  const write = async () => {
    const visit = await enter(expelled);
    await visit.command("chat.send", { channel: general, body: "no" });
  };
  await refusedAs(HIDDEN, write, "A message from a banned person");
  console.log("both bans hold");
}

async function checkRights(state, visitors) {
  const { people, role, general } = state;
  const scope = { type: "channel", id: general };
  const rights = async (visit) => {
    const { permissions } = await visit.query("access.explain", { scope });
    return BigInt(permissions);
  };
  const may = (held, bits) => (held & bits) === bits;
  const editor = people[WHO.editor].id;
  const [member] = await visitors.owner.query("access.members_by_id", { users: [editor] });
  must(member?.roles.includes(role), "a person lost their role");
  const held = await rights(visitors.editor);
  must(may(held, RIGHTS.editors), "the role lost its rights");
  must(may(held, BIT.mentionEveryone), "the channel no longer grants the role more");
  must(!may(await rights(visitors.quiet), BIT.addReactions), "a denied right came back");
  const plain = await rights(visitors.outsider);
  must(may(plain, BIT.addReactions), "everyone lost a right");
  for (const bit of [BIT.manageMessages, BIT.editKanban, BIT.mentionEveryone]) {
    must(!may(plain, bit), "everyone got a right that only a role had");
  }
}

async function checkPlaces(state, visitors) {
  const { people } = state;
  const { changed, outsider, owner, assignee } = visitors;
  const room = { channel: state.private };
  const channel = await changed.query("access.channel", room);
  must(channel.private === true && channel.name === "private", "the private channel changed");
  const readers = await owner.query("access.readers", room);
  must(
    people.slice(0, 5).every(({ id }) => readers.includes(id)),
    "a private channel lost people",
  );
  must(!readers.includes(people[WHO.outsider].id), "a private channel got new readers");
  await refusedAs(HIDDEN, () => outsider.query("access.channel", room), "A private channel");
  const newest = { ...room, from: { type: "newest" } };
  await refusedAs(HIDDEN, () => outsider.query("chat.history", newest), "Its history");
  const directs = await assignee.query("access.directs", { before: null });
  const talk = directs.items.find(({ id }) => id === state.direct);
  const both = [people[0].id, people[1].id].sort();
  must(talk !== undefined, "the conversation is gone");
  must(JSON.stringify([...talk.people].sort()) === JSON.stringify(both), "it has other people");
  console.log("the private channel and the conversation have the same people");
}

async function checkCall(state, { owner, assignee, outsider }) {
  const { call, guests, people } = state;
  const meeting = await assignee.query("meetings.get", { meeting: call.id });
  must(meeting.title === call.title, "the planned call has another title");
  must(meeting.startsAt === call.startsAt, "the planned call moved");
  must(meeting.status === "scheduled", `the planned call is ${meeting.status}`);
  must(meeting.people.includes(people[WHO.assignee].id), "nobody is invited any more");
  const peek = () => outsider.query("meetings.get", { meeting: call.id });
  await refusedAs(HIDDEN, peek, "Somebody else's call");
  const links = await owner.query("guests.links", { meeting: call.id });
  const link = (id) => links.find((found) => found.id === id);
  must(link(guests.open.id)?.maxUses === 3, "the guest link has another limit");
  must(link(guests.revoked.id)?.revoked === true, "the withdrawn guest link is back");
  const preview = await post("/v2/guest/preview", { code: guests.open.code });
  must(preview.title === call.title, "the guest link leads elsewhere");
  must(preview.startsAt === call.startsAt, "guests are told another time");
  const withdrawn = () => post("/v2/guest/preview", { code: guests.revoked.code });
  await refusedAs(HIDDEN, withdrawn, "A withdrawn guest link");
  console.log("the planned call and its guest links are the same");
}

/** A program that knows nothing of 2.0 goes on with the path and secret that it has. */
async function checkWebhook(state, { owner }, server) {
  const send = (address, content) =>
    fetch(`${server}${address}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ content }),
    });
  const content = `Sent to ${server}`;
  const response = await send(state.webhook, content);
  const answer = await response.text();
  must(response.ok, `the webhook answered ${response.status}: ${answer}`);
  const { id } = JSON.parse(answer);
  const [message] = await owner.query("chat.messages", { messages: [id] });
  const [hook] = await owner.query("webhooks.list");
  must(message?.body === content && message.channel === state.general, "its message is wrong");
  must(hook?.name === "Hook" && hook.user === message.author, "somebody else wrote its message");
  const last = state.webhook.endsWith("A") ? "B" : "A";
  const guessed = await send(`${state.webhook.slice(0, -1)}${last}`, "no");
  must(guessed.status === 404, `a wrong secret answered ${guessed.status}`);
  console.log(`the webhook works at ${server}`);
}

async function checkBoard(state, { assignee, outsider }) {
  const { board, hiddenBoard, people } = state;
  const card = await assignee.query("board.card", { card: board.card });
  const { summary } = card;
  must(summary.title === TEXTS.card && card.notes === TEXTS.cardNotes, "the card changed");
  must(summary.column === "progress" && summary.priority === "high", "the card moved");
  must(summary.dueAt === board.dueAt, "the card is due at another time");
  must(summary.labels.includes("bug"), "the card lost its label");
  must(summary.assignees.includes(people[WHO.assignee].id), "nobody has the card any more");
  const done = card.checklist.map((item) => item.done);
  must(done.length === 2 && done[0] && !done[1], "the checklist changed");
  must(card.githubLinks.length === 1, "the card lost its link");
  must(card.files.includes(board.file.id), "the card lost its file");
  const { comments } = await assignee.query("board.comments", { card: board.card, before: null });
  must(comments[0]?.body === TEXTS.cardComment, "the comment on the card changed");
  must(comments[0].author === people[WHO.assignee].id, "somebody else wrote the comment");
  const archived = await assignee.query("board.search", { board: board.id, archived: true });
  must(
    archived.hits.some((hit) => hit.card.id === board.archivedCard),
    "no card is archived",
  );
  const hidden = { card: hiddenBoard.card };
  const seen = await assignee.query("board.card", hidden);
  must(seen.summary.title === TEXTS.hiddenCard, "a card on the private board changed");
  await refusedAs(HIDDEN, () => outsider.query("board.card", hidden), "A private board");
  console.log("the boards are the same");
}

async function checkNotes(state, { outsider, careful, owner }) {
  const { notes, people } = state;
  const note = await outsider.query("notes.note", { note: notes.id });
  must(note.summary.title === TEXTS.note && note.body === TEXTS.noteBody, "the note changed");
  must(note.summary.folder === notes.folder, "the note is in another folder");
  must(note.summary.tags.includes(notes.tag), "the note lost its tag");
  const history = await outsider.query("notes.history", { note: notes.id });
  must(history.length === 2, `the note has ${history.length} revisions`);
  must(history[0].actor === people[WHO.editor].id, "somebody else wrote the last revision");
  const old = await outsider.query("notes.note", { note: notes.archived });
  must(old.summary.archived === true, "the old note isn't archived");
  const about = { about: people[WHO.editor].id };
  const own = await careful.query("people.note", about);
  must(own?.body === TEXTS.personalNote, "a personal note changed");
  must((await owner.query("people.note", about)) === null, "a personal note is no secret");
  console.log("the notes are the same");
}

async function checkPictures(state, { owner }) {
  const user = state.people[WHO.pictured].id;
  const { person, bio } = await owner.query("people.profile", { user });
  must(bio === TEXTS.bio, "the text about a person changed");
  must(person.avatar !== null, "the profile picture is gone");
  const avatar = pngSize((await download(owner, person.avatar, "the profile picture")).bytes);
  must(avatar?.width === 512 && avatar.height === 512, "the profile picture isn't a full PNG");
  const taken = await owner.query("people.profile", { user: state.people[WHO.photographed].id });
  must(taken.person.avatar !== null, "the picture from a phone is gone");
  const portrait = await download(owner, taken.person.avatar, "the picture from a phone");
  must(portrait.bytes.equals(contentOf(PORTRAIT)), "the picture from a phone changed");
  const response = await fetch(`${NEXT}/v2/workspace/logo`);
  must(response.ok, `the logo answered ${response.status}`);
  const logo = pngSize(Buffer.from(await response.arrayBuffer()));
  must(logo?.width === 1024 && logo.height === 341, "the logo isn't a full PNG");
  console.log("the SVG pictures are PNGs now, and the one from a phone is the same");
}

async function checkOwnSettings(state, { careful }, history) {
  const { general, readUpTo } = state;
  const [mark] = await careful.query("chat.unread", { channels: [general] });
  must(mark?.read === history.get(readUpTo).seq, "the read mark is at another message");
  must(mark.unread > 0, "everything counts as read");
  const chosen = await careful.query("notifications.preferences", { after: null });
  must(chosen.workspace.level === "mentions", "the notification level changed");
  must(chosen.workspace.noBroadcasts === true, "@everyone disturbs again");
  const own = chosen.channels.find(({ channel }) => channel === general);
  must(own?.preference.mute?.type === "forever", "the muted channel is loud");
  console.log("read marks and notification settings are the same");
}

async function checkBot(state, { owner }) {
  const bot = (await owner.query("bots.list")).find(({ id }) => id === state.bot.id);
  must(bot?.name === TEXTS.bot, "the bot is gone or has another name");
  must(BigInt(bot.grants) === RIGHTS.bot, "the bot may do something else");
  must(JSON.stringify(bot.channels) === JSON.stringify([state.general]), "it is in other channels");
  must(bot.tokenHint === state.bot.hint, "the bot has another token");
  // Its program ran in the old stack, and nobody has approved it here.
  must(bot.deployed === null, "the bot runs by itself");
  const { files, env } = await owner.query("bots.source", { bot: bot.id });
  const saved = files.find(({ path }) => path === "lib/words.ts");
  must(saved?.content === TEXTS.botFile, "the bot lost its code");
  must(
    env.some(({ name }) => name === "GREETING"),
    "the bot lost its variables",
  );
  console.log("the bot is there with its code and stands still");
}

/** People can go on where they stopped. */
async function checkWriting(state, { assignee, outsider }) {
  const body = "The first message on the new server";
  const { id } = await assignee.command("chat.send", { channel: state.general, body });
  const [message] = await outsider.query("chat.messages", { messages: [id] });
  must(message?.body === body, "a new message can't be read");
}

/** The code of the released app, which leaves the endings out of its imports. */
async function decision() {
  registerHooks({
    resolve(specifier, context, next) {
      const own = specifier.startsWith(".") && context.parentURL?.endsWith(".ts");
      return next(own ? `${specifier}.ts` : specifier, context);
    },
  });
  return (await import("../../packages/core/src/client-version.ts")).majorMove;
}

async function toldBy(server) {
  const response = await fetch(`${server}/api/query`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ path: "server:publicConfig", args: {}, format: "json" }),
  });
  must(response.ok, `${server} answered ${response.status} to a 1.x app`);
  return (await response.json()).value;
}

/** While the old server is frozen, apps wait. The new one sends them on. */
async function checkOldApps(expected) {
  const majorMove = await decision();
  for (const [server, wanted] of expected) {
    const { version, clientVersion } = await toldBy(server);
    const told = majorMove(LAST_APP, clientVersion, version);
    must(told === wanted, `${server} tells ${LAST_APP} "${told}" and not "${wanted}"`);
    console.log(`${version} at ${server} tells a ${LAST_APP} app: ${told}`);
  }
}

export async function moved() {
  must(NEXT !== undefined, "REHEARSAL_NEXT is missing");
  const state = load("state.json");
  const visitors = await signInAll(state);
  console.log("people sign in with their old password, and with their second factor");
  const history = await checkHistory(state, visitors);
  const startedAt = Date.now();
  const large = await wholeHistory(visitors.outsider, state.large.channel);
  console.log(`the large channel was read in ${Math.round((Date.now() - startedAt) / 1000)} seconds`);
  await checkMovedLarge(state, visitors, large);
  await checkFiles(state, visitors, history);
  await checkBans(state, visitors);
  await checkRights(state, visitors);
  await checkPlaces(state, visitors);
  await checkCall(state, visitors);
  await checkBoard(state, visitors);
  await checkNotes(state, visitors);
  await checkPictures(state, visitors);
  await checkOwnSettings(state, visitors, history);
  await checkBot(state, visitors);
  await checkWebhook(state, visitors, NEXT);
  await checkWriting(state, visitors);
  await checkOldApps([
    [WEB, "waiting"],
    [NEXT, "ready"],
  ]);
}

/** The addresses of the old server lead to the new one, as on the evening of a move. */
export async function switched() {
  const state = load("state.json");
  for (const server of [WEB, API]) {
    const config = await fetch(`${server}/v2/config`);
    must(config.ok, `${server} answered ${config.status}, so it isn't the new server`);
    must((await config.json()).apiVersion === 2, `${server} isn't the new server`);
    const discovery = await (await fetch(`${server}/.well-known/aulora.json`)).json();
    must(discovery.siteUrl === WEB, `${server} calls the site ${discovery.siteUrl}`);
    must(discovery.convexUrl === API, `${server} calls the old API ${discovery.convexUrl}`);
  }
  const page = await fetch(`${WEB}/call/guest`);
  must(page.ok, `the page for guests answered ${page.status}`);
  // The page asks this with the code that stands behind the `#` of an old link.
  const link = { code: state.guests.open.code };
  const { title } = await post("/v2/guest/preview", link, undefined, WEB);
  must(title === state.call.title, "an old guest link leads elsewhere");
  console.log("an old guest link leads to its call");
  await checkWebhook(state, { owner: await enter(state.owner) }, WEB);
  await checkOldApps([
    [WEB, "ready"],
    [API, "ready"],
  ]);
}

/** Keeps the whole report of the import, and prints what stayed behind and why. */
export async function reported() {
  const state = load("state.json");
  const report = reportIn(readFileSync(file("verify.out"), "utf8"));
  save("report/import-report.json", report);
  console.log(described(report));
  const { avatar, logo } = state.pictures;
  const problems = reportProblems(report, { bots: [state.bot.id], pictures: [avatar, logo] });
  must(problems.length === 0, problems.join("\n"));
  console.log("the import is verified, and nothing was rejected or changed for anybody");
}
