// Fills the sections of the checks' workspace, after people.mjs has made it: a library of
// notes, a board, and more channels. Mira may do everything there. Theo may only read notes, and change
// boards. Each comes from a role that nobody else has, so that a check can take it away.
//
// usage: sections.mjs <file for the IDs> [<photo>]. act.mjs reads the first, and photo.mjs has
// written the second. The channels for the iPhone's checks are only made with it: on Android they
// would push others off the screen, and its checks only know what is on it.
// Needs NODE_EXTRA_CA_CERTS with the authority of the server.
import { readFileSync, writeFileSync } from "node:fs";

import { person } from "./act.mjs";

/** Bits of `Permission` in `aulora-api`. */
const VIEW_NOTES = 34n;
const EDIT_KANBAN = 31n;
/** What everyone may do in a new workspace, but for notes. */
const USUAL = [0n, 12n, 13n, 14n, 15n, 17n, 21n, 10n, 23n, 24n, 25n, 26n, 30n, 32n, 49n];
const bits = (all) => String(all.reduce((sum, bit) => sum | (1n << bit), 0n));

const { user: mira, run, upload } = await person("mira");
const { user: theo } = await person("theo");
const ids = { mira, theo };

for (const addon of ["notes", "kanban"]) {
  await run("access.set_addon", { addon, enabled: true });
}
// Whoever is in the workspace could read and write notes otherwise.
await run("access.set_role_permissions", { role: "everyone", permissions: bits(USUAL) });
const role = { name: "Readers", permissions: bits([VIEW_NOTES]) };
ids.notes = await run("access.create_role", role);
await run("access.assign_role", { user: theo, role: ids.notes });

const [file, picture] = process.argv.slice(2);
if (picture) {
  // Where somebody writes while a check looks on.
  ids.lake = await run("access.create_channel", { kind: "text", name: "lake-path" });
  // This server has no calls, so nobody can talk in it.
  ids.fire = await run("access.create_channel", { kind: "voice", name: "fireside" });
  // Where a check writes more than a screen can show.
  ids.marks = await run("access.create_channel", { kind: "text", name: "trail-marks" });
  // With a photo that nobody has to send first. It is held sideways, so it is upright like this.
  ids.views = await run("access.create_channel", { kind: "text", name: "hut-views" });
  const about = { name: "hut.jpg", mime: "image/jpeg", dimensions: "768x1024" };
  const photo = await upload(ids.views, about, readFileSync(picture));
  const view = { channel: ids.views, body: "From the lake", attachments: [photo] };
  await run("chat.send", view);
}

// And everybody could change boards.
const planners = { name: "Planners", permissions: bits([EDIT_KANBAN]) };
ids.planners = await run("access.create_role", planners);
await run("access.assign_role", { user: theo, role: ids.planners });

ids.trips = await run("notes.create_folder", { name: "Trips" });
ids.autumn = await run("notes.create_folder", { name: "Autumn", parent: ids.trips });
ids.hut = await run("notes.create_tag", { name: "Hut", color: "#15803d" });
ids.later = await run("notes.create_tag", { name: "Later", color: "#1d4ed8" });

const SHORT = `# What to bring

- [x] Rope
- [ ] Maps
- [ ] Two pans

The [weather](https://example.test/weather) decides on Thursday.

\`\`\`
hut 2140 m
\`\`\`
`;
ids.short = await run("notes.create", {
  title: "Packing list",
  body: SHORT,
  folder: ids.autumn,
  tags: [ids.hut],
});
// For how fast typing is in a long one.
const paragraph = (at) =>
  `Paragraph ${at + 1}. From the hut the path goes along the ridge, down to the lake and back.`;
ids.long = await run("notes.create", {
  title: "The whole tour",
  body: Array.from({ length: 500 }, (_, at) => paragraph(at)).join("\n\n"),
  folder: ids.trips,
});
ids.old = await run("notes.create", { title: "Last year", body: "It rained.", tags: [ids.later] });
await run("notes.archive", { note: ids.old, archived: true });

// The four usual columns come with it.
ids.board = await run("board.create", { name: "Tour planning" });

writeFileSync(file, `${JSON.stringify(ids, null, 2)}\n`);
console.log("the library and the board are ready for the checks");
