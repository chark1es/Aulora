// What the rehearsal's 1.9.1 server holds beside people and messages: rights,
// pictures, boards, notes, one person's own settings, a bot and guest links.
// bridge-rehearsal-next.mjs looks for the same things on the 2.0 server.

import {
  contentOf,
  int64,
  mimeOf,
  must,
  mutation,
  publicConfig,
  query,
  refusal,
  sha256,
  store,
  upload,
} from "./bridge-rehearsal-client.mjs";

const DAY = 86_400_000;

/** The bits of `Permission` in packages/core/src/permissions.ts. 2.0 has the same. */
export const BIT = {
  viewChannel: 1n << 0n,
  sendMessages: 1n << 12n,
  addReactions: 1n << 17n,
  mentionEveryone: 1n << 18n,
  manageMessages: 1n << 19n,
  pinMessages: 1n << 20n,
  readHistory: 1n << 21n,
  editKanban: 1n << 31n,
};

export const RIGHTS = {
  /** The role "Editors". Everyone else has none of these. */
  editors: BIT.manageMessages | BIT.pinMessages | BIT.editKanban,
  bot: BIT.viewChannel | BIT.sendMessages | BIT.readHistory | BIT.addReactions,
};

/** Drawn as they were in browsers. 2.0 serves no SVG and must make PNGs of them. */
export const PICTURES = {
  avatar:
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">' +
    '<rect width="64" height="64" fill="#336699"/><circle cx="32" cy="32" r="20" fill="#fc0"/>' +
    "</svg>",
  logo:
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 40">' +
    '<rect width="120" height="40" rx="8" fill="#224466"/>' +
    '<text x="12" y="26" font-size="18" fill="#fff">Rehearsal</text></svg>',
};

/** The profile picture of somebody who took it with a phone. */
export const PORTRAIT = "photo.jpg";

/** Who does what, by their place in `state.people`. */
export const WHO = { assignee: 0, editor: 3, quiet: 4, careful: 5, pictured: 6, photographed: 7, outsider: 20 };

export const TEXTS = {
  bio: "A synthetic person with a picture",
  board: "Roadmap",
  card: "A card with everything",
  cardNotes: "Notes of a card ✓ é 日本",
  cardComment: "A comment on the card",
  archivedCard: "A card that was put away",
  hiddenBoard: "Only for two",
  hiddenCard: "A card that few may see",
  folder: "Handbook",
  innerFolder: "Chapters",
  tag: "important",
  note: "How we rehearse",
  noteBody: "# First\n\nThe second version of a note ✓ é 日本\n",
  archivedNote: "An old note",
  personalNote: "Only I can read what I think of them",
  bot: "Rehearsal bot",
  botFile: 'export const word = "pong";\n',
};

/** An override says who may do more or less in one channel than their roles say. */
async function seedRights(state) {
  const { owner, people, general, role } = state;
  const none = int64(0n);
  const overrides = [
    { targetId: role, targetType: "role", allow: int64(BIT.mentionEveryone), deny: none },
    {
      targetId: people[WHO.quiet].id,
      targetType: "member",
      allow: none,
      deny: int64(BIT.addReactions),
    },
  ];
  await mutation(owner, "channels:setOverrides", { channelId: general, overrides });
}

async function seedPictures(state) {
  const person = state.people[WHO.pictured];
  const type = "image/svg+xml";
  const avatar = await store(person, "members:generateAvatarUploadUrl", type, PICTURES.avatar);
  await mutation(person, "members:setAvatar", { storageId: avatar });
  await mutation(person, "members:setBio", { bio: TEXTS.bio });
  const logo = await store(state.owner, "files:generateUploadUrl", type, PICTURES.logo);
  await mutation(state.owner, "server:setLogo", { storageId: logo });
  const taken = state.people[WHO.photographed];
  const path = "members:generateAvatarUploadUrl";
  const portrait = await store(taken, path, mimeOf(PORTRAIT), contentOf(PORTRAIT));
  await mutation(taken, "members:setAvatar", { storageId: portrait });
  state.pictures = { avatar, logo, portrait };
}

async function seedBoard(state) {
  const { owner, people } = state;
  const [assignee, editor] = [people[WHO.assignee], people[WHO.editor]];
  await mutation(owner, "kanban:setEnabled", { enabled: true });
  const board = { name: TEXTS.board, private: false, memberIds: [] };
  const boardId = await mutation(owner, "kanban:createBoard", board);
  const made = (await query(owner, "kanban:listBoards")).find(({ id }) => id === boardId);
  await mutation(owner, "kanban:updateBoard", {
    boardId,
    expectedUpdatedAt: made.updatedAt,
    name: TEXTS.board,
    description: "A synthetic board",
    columns: made.columns.map((column) =>
      column.id === "progress" ? { ...column, wipLimit: 5 } : column,
    ),
    labels: [{ id: "bug", name: "Bug", color: "#cc3333" }],
    private: false,
    memberIds: made.memberIds,
  });
  // Only their role lets this person edit cards.
  const create = (title) =>
    mutation(editor, "kanban:createCard", { boardId, columnId: "todo", title });
  const cardId = await create(TEXTS.card);
  const dueAt = Date.now() + 14 * DAY;
  await mutation(editor, "kanban:updateCard", {
    cardId,
    revision: 0,
    title: TEXTS.card,
    notes: TEXTS.cardNotes,
    checklist: [
      { id: "one", text: "Done already", done: true },
      { id: "two", text: "Still open", done: false },
    ],
    githubLinks: ["https://github.com/example/example/issues/1"],
    labelIds: ["bug"],
    assigneeIds: [assignee.id],
    priority: "high",
    startAt: null,
    dueAt,
    estimateMinutes: 90,
  });
  await mutation(editor, "kanban:moveCard", { cardId, columnId: "progress" });
  const stored = await upload(editor, { kanbanBoardId: boardId }, "card.bin");
  await mutation(editor, "kanban:attachFile", { cardId, fileId: stored.id });
  await mutation(assignee, "kanbanComments:comment", { cardId, body: TEXTS.cardComment });
  const archivedCard = await create(TEXTS.archivedCard);
  await mutation(editor, "kanban:archiveCard", { cardId: archivedCard, archived: true });
  const hidden = { name: TEXTS.hiddenBoard, private: true, memberIds: [assignee.id] };
  const hiddenBoard = await mutation(owner, "kanban:createBoard", hidden);
  const few = { boardId: hiddenBoard, columnId: "todo", title: TEXTS.hiddenCard };
  const hiddenCard = await mutation(owner, "kanban:createCard", few);
  state.board = { id: boardId, card: cardId, dueAt, file: stored, archivedCard };
  state.hiddenBoard = { id: hiddenBoard, card: hiddenCard };
}

async function seedNotes(state) {
  const { owner, people } = state;
  await mutation(owner, "workspaceNotes:setEnabled", { enabled: true });
  const folder = await mutation(owner, "workspaceNotes:createFolder", { name: TEXTS.folder });
  const inner = { name: TEXTS.innerFolder, parentId: folder };
  const innerFolder = await mutation(owner, "workspaceNotes:createFolder", inner);
  const tag = await mutation(owner, "workspaceNotes:createTag", {
    name: TEXTS.tag,
    color: "#336699",
  });
  const note = { folderId: innerFolder, title: TEXTS.note, tagIds: [tag] };
  const noteId = await mutation(owner, "workspaceNotes:createNote", {
    ...note,
    body: "The first version",
  });
  const change = { ...note, noteId, revision: 0, body: TEXTS.noteBody };
  await mutation(people[WHO.editor], "workspaceNotes:updateNote", change);
  const old = { title: TEXTS.archivedNote, body: "" };
  const archived = await mutation(owner, "workspaceNotes:createNote", old);
  await mutation(owner, "workspaceNotes:archiveNote", { noteId: archived, archived: true });
  const personal = { targetUserId: people[WHO.editor].id, body: TEXTS.personalNote };
  await mutation(people[WHO.careful], "notes:upsert", personal);
  state.notes = { id: noteId, folder: innerFolder, tag, archived };
}

/** What one person set for themselves: how far they read, and what may disturb them. */
async function seedReader(state) {
  const { people, general } = state;
  const person = people[WHO.careful];
  const readUpTo = state.messages.filter(({ channelId }) => channelId === general)[200].id;
  const mark = { channelId: general, lastReadMessageId: readUpTo };
  await mutation(person, "readStates:set", mark);
  const everywhere = { scope: "server", level: "mentions", suppressMassMentions: true };
  await mutation(person, "notifications:setPref", everywhere);
  await mutation(person, "notifications:setChannelMuted", { channelId: general, muted: true });
  state.readUpTo = readUpTo;
}

async function seedBot(state) {
  const { owner, general } = state;
  const bot = { name: TEXTS.bot, description: "Answers !ping", language: "typescript" };
  const { botId } = await mutation(owner, "bots:create", { ...bot, template: "hello" });
  await mutation(owner, "bots:saveFiles", {
    botId,
    files: [{ path: "lib/words.ts", content: TEXTS.botFile }],
  });
  const variable = { name: "GREETING", value: "synthetic" };
  await mutation(owner, "bots:setEnv", { botId, set: [variable], remove: [] });
  const rights = { grants: int64(RIGHTS.bot), allowedChannelIds: [general] };
  await mutation(owner, "bots:setPermissions", { botId, ...rights });
  const { token } = await mutation(owner, "bots:rotateToken", { botId });
  // From here on the runner of the 1.x stack may run it.
  await mutation(owner, "bots:update", { botId, enabled: true });
  state.bot = { id: botId, hint: token.slice(-4) };
}

async function seedGuests(state) {
  const { owner, call } = state;
  await mutation(owner, "addons:setEnabled", { addon: "guestCalls", enabled: true });
  const create = (label) =>
    mutation(owner, "guestCalls:createLink", {
      scheduledCallId: call.id,
      label,
      maxUses: 3,
      expiresInMs: 7 * DAY,
    });
  const [open, revoked] = [await create("For guests"), await create("Withdrawn")];
  await mutation(owner, "guestCalls:revokeLink", { linkId: revoked.linkId });
  state.guests = {
    open: { id: open.linkId, code: open.token },
    revoked: { id: revoked.linkId, code: revoked.token },
  };
}

/** Fills a 1.9.1 server that has people, channels, messages and a planned call. */
export async function seedContent(state) {
  await seedRights(state);
  await seedPictures(state);
  await seedBoard(state);
  await seedNotes(state);
  await seedReader(state);
  await seedBot(state);
  await seedGuests(state);
}

async function samePicture(url, content, what) {
  must(typeof url === "string", `${what} is gone`);
  const response = await fetch(url);
  must(response.ok, `${what} answered ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  must(sha256(bytes) === sha256(content), `${what} changed`);
}

async function checkRights(state) {
  const { people, thread, role, owner } = state;
  const reaction = { messageId: thread.quote, emoji: "👍" };
  const quiet = people[WHO.quiet];
  await refusal(() => mutation(quiet, "reactions:toggle", reaction), "A denied reaction");
  const found = (await query(owner, "roles:list")).find(({ id }) => id === role);
  must(BigInt(found?.permissions ?? 0) === RIGHTS.editors, "the role has other rights");
}

async function checkBoard(state) {
  const { board, hiddenBoard, people } = state;
  const reader = people[WHO.assignee];
  const cards = await query(reader, "kanban:listCards", { boardId: board.id });
  const card = cards.find(({ _id }) => _id === board.card);
  must(card?.title === TEXTS.card && card.notes === TEXTS.cardNotes, "the card changed");
  must(card.fileIds.includes(board.file.id), "the card lost its file");
  const page = { cardId: board.card, paginationOpts: { numItems: 10, cursor: null } };
  const comments = await query(reader, "kanbanComments:comments", page);
  must(comments.page[0]?.body === TEXTS.cardComment, "the comment on the card changed");
  const hidden = { boardId: hiddenBoard.id };
  const outsider = people[WHO.outsider];
  await refusal(() => query(outsider, "kanban:listCards", hidden), "Reading a private board");
}

/** Reads the same things back on 1.x, after every step that could have changed them. */
export async function checkContent(state) {
  const { owner, people, general } = state;
  await checkRights(state);
  const profile = { userId: people[WHO.pictured].id };
  const { avatarUrl, bio } = await query(owner, "members:profile", profile);
  must(bio === TEXTS.bio, "the text about a person changed");
  await samePicture(avatarUrl, PICTURES.avatar, "the profile picture");
  const taken = { userId: people[WHO.photographed].id };
  const portrait = (await query(owner, "members:profile", taken)).avatarUrl;
  await samePicture(portrait, contentOf(PORTRAIT), "the picture from a phone");
  await samePicture((await publicConfig()).logoUrl, PICTURES.logo, "the logo");
  await checkBoard(state);
  const note = await query(owner, "workspaceNotes:get", { noteId: state.notes.id });
  must(note.title === TEXTS.note && note.body === TEXTS.noteBody, "the note changed");
  const reader = people[WHO.careful];
  const mark = await query(reader, "readStates:get", { channelId: general });
  must(mark?.lastReadMessageId === state.readUpTo, "the read mark moved");
  const settings = await query(reader, "notifications:getPrefs");
  must(settings.length === 2, `expected 2 notification settings, found ${settings.length}`);
  const bot = await query(owner, "bots:get", { botId: state.bot.id });
  const saved = bot?.files.find(({ path }) => path === "lib/words.ts");
  must(saved?.content === TEXTS.botFile, "the bot lost its code");
  must(bot.enabled && bot.envNames.includes("GREETING"), "the bot changed");
  const guest = await query(null, "guestCalls:preview", { token: state.guests.open.code });
  must(guest.title === state.call.title, "the guest link leads elsewhere");
  const withdrawn = { token: state.guests.revoked.code };
  await refusal(() => query(null, "guestCalls:preview", withdrawn), "A withdrawn guest link");
}
