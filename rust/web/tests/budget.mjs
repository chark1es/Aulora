// Fails when a page has grown past what it may cost to download. If the first
// screen comes near its limit, move something that it doesn't need into a part
// (see apps/web/src/parts.rs) instead of raising this.
// usage: budget.mjs <built client>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync } from "node:zlib";

const assets = join(process.argv[2], "assets");
const files = readdirSync(assets);
const size = (name) => brotliCompressSync(readFileSync(join(assets, name))).length;
const sizes = new Map(
  files.filter((name) => /\.(wasm|ttf)$/.test(name)).map((name) => [name, size(name)]),
);
const sum = (names) => names.reduce((all, name) => all + sizes.get(name), 0);
const like = (pattern) => [...sizes.keys()].filter((name) => pattern.test(name));

// Each file by itself.
const limits = [
  ["First screen, Wasm", /^app\./, 550_000],
  ["Guest page, Wasm", /^guest\./, 60_000],
  ["Fonts", /\.ttf$/, 120_000],
  ["Later: sign-in", /^part-sign_in\./, 30_000],
  // A person's page also says why they have each right, bans for a chosen time with a
  // reason, and removes a lost second factor.
  ["Later: people and invites", /^part-people\./, 37_000],
  // With their groups and the list of other servers, which took 8 kB.
  ["Later: settings", /^part-settings\./, 48_000],
  ["Later: administration", /^part-admin\./, 47_000],
  ["Later: invites, bans and the log", /^part-comings\./, 45_000],
  ["Later: the server, for its owners", /^part-server\./, 51_500],
  ["Later: webhooks, bots and tokens", /^part-bots\./, 23_000],
  ["Later: one bot", /^part-bot\./, 65_500],
  ["Later: connected accounts", /^part-connections\./, 41_500],
  // The estimate, until it is measured again without its dialogs.
  ["Later: the calendar", /^part-calendar\./, 70_000],
  ["Later: dialogs of the calendar", /^part-calendar_dialogs\./, 45_000],
  ["Later: GitHub", /^part-github\./, 76_000],
  ["Later: GitHub under messages", /^part-github_cards\./, 28_000],
  ["Later: board", /^part-board\./, 80_000],
  ["Later: one card", /^part-card\./, 85_000],
  // Of the list of channels and a channel's header, which the first screen had before.
  ["Later: dialogs of channels", /^part-dialogs\./, 25_000],
  ["Later: calls", /^part-calls\./, 40_000],
  ["With the first call: its engine", /^part-call\./, 38_000],
  ["With the first call: its stage", /^part-stage\./, 18_000],
  ["Later: settings of a board", /^part-board_settings\./, 40_000],
  ["Later: showing attachments", /^part-attached\./, 30_000],
  // A third of it finds and takes out where and with what a photo, film or voice was
  // made, in 13 formats. It comes with the first file that somebody picks.
  ["Later: uploading", /^part-attach\./, 88_000],
  ["Later: the library of notes", /^part-notes\./, 45_000],
  ["Later: one note", /^part-note\./, 50_000],
  ["Later: lists of files", /^part-files\./, 30_000],
  ["Later: one file", /^part-file\./, 35_000],
];
// What someone waits for who opens such a page first: the first screen, these
// parts, and what they share with others.
const USUAL = 700_000;
const waits = {
  sign_in: ["Sign-in", ["sign_in"], 660_000],
  // The card opens beside its board.
  card: ["One card, by its link", ["board", "card"], 750_000],
  connections: ["Connected accounts", ["settings", "connections"], USUAL],
  // They open over the days.
  calendar_dialogs: ["An event in the calendar", ["calendar", "calendar_dialogs"], USUAL],
  // Its stage and the engine follow whoever joins.
  stage: ["A call, by its link", ["calls", "stage", "call"], 750_000],
  comings: ["Invites, bans and the log", ["comings"], USUAL],
  server: ["The server, for its owners", ["server"], USUAL],
  bots: ["Webhooks, bots and tokens", ["bots"], USUAL],
  bot: ["One bot, by its link", ["bot"], USUAL],
  board_settings: ["Settings of a board", ["board", "board_settings"], USUAL],
};

// The script that loads the parts says which shared files each of them needs.
const loader = readFileSync(join(assets, files.find((name) => /^app-parts\./.test(name))), "utf8");
const needs = new Map();
const entry =
  /(?:const (\w+) = |__wasm_split_load_(\w+) = wrapAsyncCb\()makeLoad\([^]*?"\.\/(part-[^"]+)"[^]*?, \[([^\]]*)\]\)/g;
for (const [, shared, part, file, others] of loader.matchAll(entry)) {
  needs.set(shared ?? part, { file, others: others.match(/\w+/g) ?? [], part });
}
const wanted = (name, all = new Set()) => {
  const { file, others } = needs.get(name);
  all.add(file);
  for (const other of others) wanted(other, all);
  return all;
};

let over = false;
const row = (name, bytes, limit) => {
  // Nothing found means that the names changed, and not that it is small.
  over ||= bytes > limit || bytes === 0;
  console.log(`| ${name} | ${bytes} | ${limit} |`);
};
console.log("| file | brotli | limit |\n|---|---|---|");
for (const [name, pattern, limit] of limits) row(name, sum(like(pattern)), limit);
// Large enough to be watched by itself, so that it doesn't hide what the others share.
const around = new Set(["calls", "stage"]);
const users = (chunk) =>
  [...needs.values()].filter(({ part, others }) => part && others.includes(chunk));
const ofCalls = [...needs].filter(
  ([name, { part }]) => !part && users(name).every((user) => around.has(user.part)),
);
row("Later: what calls and their stage share", sum(ofCalls.map(([, { file }]) => file)), 62_000);
console.log("\n| opened first | brotli, all together | limit |\n|---|---|---|");
const counted = new Set(limits.flatMap(([, pattern]) => like(pattern)));
for (const name of [...needs.values()].flatMap(({ part }) => part ?? [])) {
  const [title, parts, limit] = waits[name] ?? [name, [name], USUAL];
  const loaded = new Set([...like(/^app\./), ...parts.flatMap((part) => [...wanted(part)])]);
  row(title, sum([...loaded]), limit);
  // A shared file has no limit of its own, because it counts here.
  for (const file of loaded) if (/^part-chunk_/.test(file)) counted.add(file);
}
for (const file of sizes.keys()) {
  if (counted.has(file)) continue;
  over = true;
  console.error(`${file} has no limit`);
}
if (over) {
  console.error("over the budget");
  process.exitCode = 1;
}
