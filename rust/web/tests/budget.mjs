// Fails when a page has grown past what it may cost to download. If the first
// screen comes near its limit, move something that it doesn't need into a part
// (see apps/web/src/parts.rs) instead of raising this.
// usage: budget.mjs <built client> [--warn]
// `size` in rust-web.yml decides. The image of the proxy has a build of its own, which is
// some bytes larger, so there it only warns: a server doesn't stay away for some bytes.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync } from "node:zlib";

const warns = process.argv[3] === "--warn";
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
  ["First screen, Wasm", /^app\..*\.wasm$/, 550_000],
  ["Guest page, Wasm", /^guest\..*\.wasm$/, 72_100],
  // The engine and the rules of a call. The client has them in two parts.
  // Nothing of a guest's voice leaves before they have seen the notice for a while, and nothing at
  // all once they have left. Measured at 93,997.
  ["Guest page, later: the call", /^guest-part-(?!cover\.)/, 95_900],
  ["Guest page, when chosen: what covers a room", /^guest-part-cover\./, 8_350],
  ["Fonts", /\.ttf$/, 120_000],
  // Its weights alone are 87 kB, which nothing makes smaller. 170,306 when it was measured.
  ["When chosen: the noise network", /^quiet\..*\.wasm$/, 175_000],
  // Its weights alone are 191 kB. About 3 % above what it measures.
  ["When chosen: what finds a person", /^cover\..*\.wasm$/, 211_000],
  ["When chosen: what covers a room", /^part-cover\./, 7_900],
  // The steps are shared with the apps. There one can also claim a server that nobody owns.
  // What somebody waits for has its own limit: see "Sign-in" below. After a visit to a provider it
  // goes on to the invitation or link that somebody came with. Measured at 25,738.
  ["Later: sign-in", /^part-sign_in\./, 26_300],
  // A person's page also says why they have each right, bans for a chosen time with a
  // reason, and removes a lost second factor.
  ["Later: people and invites", /^part-people\./, 37_000],
  // Finding the uploaded pictures of people and the logo, and drawing one for whoever has
  // none. It loads first, and no page waits for it.
  ["Later: pictures of people", /^part-faces\./, 32_500],
  // With their groups and the list of other servers, which took 8 kB.
  // Saves of one form go one after the other. Measured at 48,329.
  ["Later: settings", /^part-settings\./, 49_300],
  ["Later: going somewhere by name", /^part-jump\./, 18_000],
  ["Later: who is here", /^part-here\./, 32_000],
  // For an account that isn't a member yet, and for whoever has an invite.
  ["Later: joining", /^part-join\./, 12_000],
  // The list of threads follows what others write while somebody looks at it. Measured at 20,737.
  ["Later: one's threads, and filling the index", /^part-threads\./, 21_300],
  // Half of it is the list: 1,923 emojis with their names, codes and search words. Two
  // people can have a skin tone each, and choosing those took 4 kB.
  ["Later: emojis", /^part-emoji\./, 67_500],
  // Its forms leave alone what is typed before the server's answer. Measured at 48,211.
  ["Later: administration", /^part-admin\./, 49_700],
  ["Later: invites, bans and the log", /^part-comings\./, 45_000],
  // With the switch for nightly backups, and how updates come. Measured at 52,477.
  ["Later: the server, for its owners", /^part-server\./, 54_100],
  ["Later: webhooks, bots and tokens", /^part-bots\./, 28_700],
  ["Later: one bot", /^part-bot\./, 65_500],
  ["Later: connected accounts", /^part-connections\./, 31_000],
  ["Later: the calendar", /^part-calendar\./, 54_000],
  // It was 38 kB before answers to invitations and changes of series, and 50 kB before a note
  // stayed until Google has it and an event waited until this browser has stored it. Measured
  // at 54,063, with some code for sorting that has gone since. Start and end each keep their exact
  // moment: 55,635.
  ["Later: dialogs of the calendar", /^part-calendar_dialogs\./, 56_700],
  // Also choosing an issue for a card, and keeping the words of a comment that GitHub refused,
  // with a way to send them again. Refreshing a pull request also reloads changed patches, and
  // card creation previews can retry. Measured at 94,177.
  ["Later: GitHub", /^part-github\./, 96_000],
  ["Later: GitHub under messages", /^part-github_cards\./, 28_000],
  // All boards with the search in them. The board had them, and so did a link to a card.
  ["Later: the list of boards", /^part-boards\./, 25_000],
  ["Later: board", /^part-board\./, 80_000],
  // Forms and dialogs that a card had, and the choices of the filter.
  // A line that is on its way counts as saved only once the server has it, and removed-line
  // drafts remain recoverable. Measured at 34,341.
  ["Later: changing a card", /^part-board_tools\./, 35_500],
  ["Later: one card", /^part-card\./, 85_000],
  // Of the list of channels, a channel's header and a message, which the first screen had
  // before, and what a search for messages finds. The search for people is in it too.
  // Chat corrections now compare against the current server message before overwriting.
  // Measured at 57,877.
  ["Later: dialogs of channels and messages", /^part-dialogs\./, 59_500],
  // With what calls alone needed of the shared files, which was cut differently before. It also
  // knows whether the notice about a transcript is in sight. Measured at 63,352.
  ["Later: calls", /^part-calls\./, 64_600],
  // With how a screen is shared, noise and what stands behind a person. 22,914 when it was
  // measured.
  ["Later: choosing devices", /^part-devices\./, 28_000],
  ["With the first call: its small window", /^part-small\./, 15_000],
  // With the way of a voice to transcripts, and also with more of the shared files.
  ["With the first call: its engine", /^part-call\./, 60_200],
  ["With the first call: its stage", /^part-stage\./, 18_000],
  ["With the first transcript: the way of a voice", /^part-voice\./, 9_500],
  ["Later: moderating a call", /^part-moderate\./, 10_000],
  // With the note of a meeting, and older meetings page by page.
  ["Later: meetings", /^part-meetings\./, 37_500],
  ["Later: who waits for a meeting or a call", /^part-doors\./, 6_500],
  ["Later: planning a meeting", /^part-planning\./, 22_200],
  // Orders list responses and hides revoked/expired links. Measured at 17,181.
  ["Later: links for guests", /^part-links\./, 17_800],
  // With the text beside a call.
  ["Later: one transcript", /^part-transcripts\./, 40_900],
  ["Later: the list of transcripts", /^part-library\./, 20_500],
  ["Later: settings for transcripts", /^part-transcription\./, 17_000],
  // Its forms send only what somebody changed, and ask if the same was changed elsewhere.
  // A yes to deleting a board names every card that was there. Measured at 26,807.
  ["Later: settings of a board", /^part-board_settings\./, 27_300],
  ["Later: showing attachments", /^part-attached\./, 30_000],
  // It comes with the first file that somebody picks. Most of it is what it shares with a
  // folder: see below.
  ["Later: uploading", /^part-attach\./, 25_200],
  // Guards creation form resets, delete-only folder/tag actions and double submits.
  // Measured at 51,023.
  ["Later: the library of notes", /^part-notes\./, 52_500],
  ["Later: one note", /^part-note\./, 50_800],
  // Handles failed notification checks with retry and reconnect refresh. Measured at 114,056.
  ["Later: notices", /^part-notices\./, 116_500],
  ["Later: For you", /^part-for_you\./, 20_000],
  ["Later: settings of notices", /^part-notice_settings\./, 40_000],
  ["Later: lists of files", /^part-files\./, 30_000],
  ["Later: the pages of a PDF", /^part-pages\./, 26_000],
  ["Later: documents and slides", /^part-paper\./, 22_000],
  // It was about 27,000 before it showed numbers as the format of their cell says.
  // Since nothing else writes decimals by itself, it has that code alone. Measured at 34,625
  // with the formats of whole rows and columns.
  ["Later: tables", /^part-sheet\./, 35_300],
  ["Later: the versions of a file", /^part-versions\./, 15_500],
  ["Later: name, place and people of a file", /^part-file_dialog\./, 22_500],
  ["Later: what a search for files finds", /^part-hits\./, 9_000],
  ["Later: a whole folder", /^part-folder\./, 22_500],
  // Only for whoever has connected Google.
  ["Later: Google Drive", /^part-google\./, 38_600],
  ["Later: one file", /^part-file\./, 31_000],
];
// What someone waits for who opens such a page first: the first screen, these
// parts, and what they share with others.
const USUAL = 700_000;
const waits = {
  // The first screen gave 7,000 to the shared files, and this page needs most of them. Measured at 701,565.
  github: ["GitHub", ["github"], 731_700],
  admin: ["Administration", ["admin"], 740_600],
  settings: ["Settings", ["settings"], 727_000],
  // The cutter can put a shared file more or less here: 697,106 before, with the same calls.
  calls: ["Calls, before one is open", ["calls"], 721_500],
  notices: ["The rules of notices", ["notices"], USUAL],
  dialogs: ["A dialog of a channel or message", ["dialogs"], 739_900],
  calendar: ["The calendar", ["calendar"], USUAL],
  sign_in: ["Sign-in", ["sign_in"], 676_000],
  // The card opens beside its board.
  // Also what didn't get into the board, which stays until somebody decides, and drafts of
  // removed checklist lines. Measured at 803,688.
  card: ["One card, by its link", ["board", "card"], 806_000],
  // It is a group of the settings, and stands on their page.
  connections: ["Connected accounts", ["settings", "connections"], 775_000],
  // They open over the days, like a card over its board.
  calendar_dialogs: ["An event in the calendar", ["calendar", "calendar_dialogs"], 763_000],
  // They open beside what is said about the file.
  paper: ["A document, by its link", ["file", "paper"], USUAL],
  sheet: ["A table, by its link", ["file", "paper", "sheet"], 747_000],
  versions: ["A file with its versions", ["file", "versions"], USUAL],
  file_dialog: ["A file with its dialog", ["file", "file_dialog"], USUAL],
  hits: ["A search for files", ["files", "hits"], USUAL],
  google: ["Google Drive", ["files", "google"], USUAL],
  pages: ["A PDF, by its link", ["file", "pages"], 713_000],
  // Nobody opens only the engine. It comes with the stage.
  call: ["The engine of a call", ["call"], USUAL],
  // Its stage and the engine follow whoever joins.
  stage: ["A call, by its link", ["calls", "stage", "call"], 814_300],
  comings: ["Invites, bans and the log", ["comings"], USUAL],
  server: ["The server, for its owners", ["server"], USUAL],
  bots: ["Webhooks, bots and tokens", ["bots"], USUAL],
  bot: ["One bot, by its link", ["bot"], 716_000],
  board_settings: ["Settings of a board", ["board", "board_settings"], 731_900],
  // Who waits stands above every page, and there it is loaded at once.
  meetings: ["Meetings", ["meetings", "doors"], USUAL],
  // These open over that page, like a card over its board.
  planning: ["Planning a meeting", ["meetings", "doors", "planning"], 750_000],
  links: ["Links for guests", ["meetings", "doors", "links"], 750_000],
  library: ["Meetings with the transcripts", ["meetings", "doors", "library"], 750_000],
  transcription: [
    "Settings for transcripts",
    ["meetings", "doors", "library", "transcription"],
    750_000,
  ],
  // It needs the rules, which otherwise come after the first screen.
  for_you: ["For you, by its link", ["notices", "for_you"], 750_000],
  // Without the rules (`notices`), because this page doesn't wait for them: it shows and changes
  // everything that is stored in this browser before they come, and "the settings of this browser
  // can be changed already" in 14-notices.spec.mjs holds that.
  notice_settings: ["Settings of notices", ["settings", "notice_settings"], 780_600],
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
const row = (name, bytes, limit, ...more) => {
  // Nothing found means that the names changed, and not that it is small.
  if (bytes > limit || bytes === 0) {
    over = true;
    console.error(`${warns ? "warning: " : ""}over the budget: ${name}, ${bytes} of ${limit}`);
  }
  console.log(`| ${[name, bytes, limit, ...more].join(" | ")} |`);
};
console.log("| file | brotli | limit |\n|---|---|---|");
for (const [name, pattern, limit] of limits) row(name, sum(like(pattern)), limit);
// Large enough to be watched by itself, so that it doesn't hide what the others share.
const ofMeetings = new Set([
  "meetings",
  "doors",
  "planning",
  "links",
  "library",
  "transcripts",
  "transcription",
]);
const around = new Set(["calls", "cover", "stage", "devices", "moderate", "small", "voice", ...ofMeetings]);
const users = (chunk) =>
  [...needs.values()].filter(({ part, others }) => part && others.includes(chunk));
/** Which shared files only these load. */
const only = (parts) =>
  [...needs]
    .filter(([name, { part }]) => !part && users(name).every((user) => parts.has(user.part)))
    .map(([, { file }]) => file);
const theirs = new Set(only(ofMeetings));
const withCalls = only(around).filter((file) => !theirs.has(file));
// The cutter moves code between these two and the parts: 8,000 bytes went from the first to the
// second when nothing in either had grown. So look at both together.
row("Later: what the parts of meetings share", sum([...theirs]), 46_600);
row("Later: what calls, their stage and meetings share", sum(withCalls), 35_000);
// A third of it finds and takes out where and with what a photo, film or voice was made, in
// 13 formats.
const uploads = only(new Set(["attach", "folder"]));
row("Later: what uploading and a whole folder share", sum(uploads), 71_700);
// The files matter too: behind a proxy that only speaks HTTP/1.1, a browser fetches six at once.
console.log("\n| opened first | brotli, all together | limit | files |\n|---|---|---|---|");
const counted = new Set(limits.flatMap(([, pattern]) => like(pattern)));
for (const name of [...needs.values()].flatMap(({ part }) => part ?? [])) {
  const [title, parts, limit] = waits[name] ?? [name, [name], USUAL];
  const loaded = new Set([...like(/^app\./), ...parts.flatMap((part) => [...wanted(part)])]);
  row(title, sum([...loaded]), limit, loaded.size);
  // A shared file has no limit of its own, because it counts here.
  for (const file of loaded) if (/^part-chunk_/.test(file)) counted.add(file);
}
for (const file of sizes.keys()) {
  if (counted.has(file)) continue;
  over = true;
  console.error(`${file} has no limit`);
}
if (over && !warns) process.exitCode = 1;
