import { page, ok, ev, go, active, center, curDest, tabCount, announced, paletteOpen, settle, shot, fx, fire, sendOn, inputValue, toastText, pressedOf, clearAnnounce } from "./harness.mjs";

/* ===================================================================================================
   01g: council decisions (a)–(d) and findings 1–8
   =================================================================================================== */
/* ===== (a) Mod+\ = Show in the other pane ========================================================== */
await go();
await page.focus("#composer");
let d0 = await tabCount(".drive");
await page.keyboard.press("Control+Backslash");
ok("a Mod+\\ shows design-review in the other pane (new tab there), focus follows, the original stays", await ev(() =>
  document.querySelector(".drive .tab.current").dataset.dest === "design-review" && document.querySelector(".drive").classList.contains("focused") &&
  document.activeElement.closest(".drive") !== null && !!document.querySelector('.pane:first-of-type .tab[data-dest="design-review"]')) && (await tabCount(".drive")) === d0 + 1);
await page.keyboard.press("F6");
await page.keyboard.press("Control+Backslash");
ok("a Mod+\\ again reuses the matching tab in the other pane, adds none", (await tabCount(".drive")) === d0 + 1 && (await curDest(".drive")) === "design-review");
await go("#focus-right");
await page.keyboard.press("Control+Backslash");
ok("a from the right pane: Q3 roadmap shows in the left pane, which becomes focused", (await curDest()) === "q3" && (await ev(() => document.querySelector(".pane:first-of-type").classList.contains("focused") && document.querySelectorAll('.drive .tab[data-dest="q3"]').length === 1)));
await go();
await page.click(".drive .split-btn");
ok("a the right strip's button is Mod+\\ for its own pane", (await curDest()) === "q3" && (await ev(() => document.querySelector(".pane:first-of-type").classList.contains("focused"))));
await go();
ok("a every strip's button is named 'Show in the other pane' and advertises Mod+\\", await ev(() => [...document.querySelectorAll(".split-btn")].every((b) => b.getAttribute("aria-label") === "Show in the other pane" && b.getAttribute("aria-keyshortcuts") === "Control+\\" && b.querySelector(".tip kbd").textContent === "Ctrl+\\")));
await go("#single-pane");
await page.focus("#composer");
await page.keyboard.press("Control+Backslash");
ok("a single pane: Mod+\\ splits right; the new chat pane draws design-review, the left keeps its 4 tabs", await ev(() => {
  const c = document.querySelector(".chat2");
  return c.offsetParent !== null && c.classList.contains("focused") && c.querySelector(".conversation h1").textContent === "design-review" &&
    document.getElementById("composer-theo").getAttribute("aria-label") === "Message #design-review" && c.querySelectorAll(".tab").length === 1 &&
    document.querySelectorAll(".pane:first-of-type .tab").length === 4 && document.activeElement.id === "composer-theo" && !document.body.classList.contains("single");
}));

/* ===== (b) Mute and Deafen are global call-safety keys ============================================= */
await go();
await page.click(".server");
await page.keyboard.press("Control+Shift+m");
ok("b Mod+Shift+M inside an open menu mutes; the menu stays open and focus stays on its item", (await pressedOf("mute")) === "true" && (await ev(() => !document.getElementById("switcher").hidden && !!document.activeElement.closest("#switcher"))));
ok("b each press shows the toast and announces it", (await toastText()) === "Microphone muted" && (await announced()) === "Microphone muted");
await page.keyboard.press("Escape");
await page.keyboard.press("Control+k");
await page.keyboard.press("Control+Shift+d");
ok("b Mod+Shift+D with the palette open: deafened, palette open, focus in the field", (await pressedOf("deafen")) === "true" && (await paletteOpen()) && (await active()).id === "palette-input" && (await toastText()) === "Deafened");
ok("b the toast is drawn above the palette's scrim", await ev(() => { const r = document.getElementById("toast").getBoundingClientRect(); const e = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!e && !!e.closest("#toast"); }));
ok("b …and nothing behind the palette was marked read (Chat stays 4)", await ev(() => document.getElementById("chat-count").textContent === "4"));
await page.keyboard.press("Escape");
await go("#chat-split-list");
await page.keyboard.press("Control+Shift+m");
ok("b in the directory overlay: muted, overlay still open, focus still in its filter", (await pressedOf("mute")) === "true" && (await ev(() => !document.getElementById("directory-2").hidden && !!document.activeElement.closest("#directory-2"))));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await page.keyboard.press("Control+Shift+m");
ok("b in an empty pane: muted, the empty state keeps focus", (await pressedOf("mute")) === "true" && (await ev(() => document.activeElement === document.querySelector(".pane-empty button"))));
await go();
await page.focus("#composer");
await fire({ key: "M", code: "KeyM", ctrlKey: true, shiftKey: true, isComposing: true });
ok("b IME composition wins over the call keys", (await pressedOf("mute")) === "false" && (await toastText()) === null);
await page.click(".rail .leave-call");
await clearAnnounce();
await page.focus("#composer");
await page.keyboard.press("Control+Shift+m");
ok("b outside a call the keys are unbound: no toggle, no toast, no announcement", (await pressedOf("mute")) === "false" && (await toastText()) === null && (await announced()) === "" && (await ev(() => document.querySelector(".callbar").offsetParent === null)));

/* ===== (c) The connector needs adjacent viewports ================================================== */
const hoverLinked = async () => {
  await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps p").getBoundingClientRect(); return [r.left + 40, r.top + 8]; })));
  await settle();
};
const threadState = () => ev(() => ({ line: !document.getElementById("threadline").hasAttribute("hidden"), tick: getComputedStyle(document.querySelector("#offline-maps .tick")).borderTopWidth, anchor: document.querySelector(".page .anchor").classList.contains("thread-on") }));
await go("#doc-left");
await hoverLinked();
let ts = await threadState();
ok("c #doc-left: the docked directory sits between the viewports, so no connector; both ends stay emphasized", !ts.line && ts.tick === "3px" && ts.anchor, ts);
await shot("doc-left.png");
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await hoverLinked();
ts = await threadState();
ok("c directory collapsed: the viewports are adjacent and the connector draws", ts.line && ts.tick === "3px" && ts.anchor, ts);
ok("H #doc-left: line leaves through the gutter to the row's start, cubic to the anchor's right edge", await ev(() => {
  const d = document.querySelector("#threadline path").getAttribute("d");
  const m = /^M([\d.]+) ([\d.]+)H([\d.]+)C[\d. ]+ ([\d.]+) ([\d.]+)$/.exec(d);
  if (!m || document.getElementById("threadline").hasAttribute("hidden")) return d;
  const t = document.querySelector("#offline-maps .tick").getBoundingClientRect(), row = document.getElementById("offline-maps").getBoundingClientRect(), a = document.querySelector(".page .anchor").getBoundingClientRect();
  return Math.abs(+m[1] - t.left) < 0.5 && Math.abs(+m[3] - row.left) < 0.5 && Math.abs(+m[4] - a.right) < 0.5 && Math.abs(+m[5] - (a.top + a.height / 2)) < 0.5 ? true : [d, t.left, row.left, a.right];
}));
ok("H #doc-left: the gutter segment crosses no text (time is right of the tick)", await ev(() => { const t = document.querySelector("#offline-maps .tick").getBoundingClientRect(), time = document.querySelector("#offline-maps time").getBoundingClientRect(); return time.left >= t.right; }));
await shot("fixture-doc-left-connected.png");
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await hoverLinked();
ts = await threadState();
ok("c directory opened again: the connector is hidden again (recomputed on directory change)", !ts.line && ts.anchor, ts);
await go("#doc-left");
await fx.narrow(900);
await settle();
await hoverLinked();
ts = await threadState();
ok("c resize: the chat pane narrows under 520px, its directory collapses (I-9) and the connector draws", ts.line && (await ev(() => document.getElementById("directory-1").hidden)), ts);
await go();
await hoverLinked();
ok("c default split: the viewports are adjacent (only the pane border between them)", (await threadState()).line);

/* ===== (d) Shortcut registry, rebinding, layouts, reachability ===================================== */
await go();
ok("d rebind() accepts a free binding", await ev(() => rebind("search", ["Mod+Shift+J"])));
ok("d every label follows the registry: field, its kbd, the palette hint", await ev(() => document.getElementById("search").getAttribute("aria-keyshortcuts") === "Control+Shift+J" && document.querySelector(".search kbd").textContent === "Ctrl+Shift+J" && document.querySelector(".palette-field .hint kbd").textContent === "Ctrl+Shift+J"));
await page.focus("#composer");
await page.keyboard.press("Control+Shift+f");
ok("d …and dispatch follows it: the old key no longer searches", (await active()).id === "composer");
await page.keyboard.press("Control+Shift+j");
ok("d …the new one does", (await active()).id === "search");
await clearAnnounce();
ok("d a binding another command uses is refused, and the conflict is named", (await ev(() => rebind("find", ["Mod+K"]))) === false && /already used by palette/.test(await announced()));
await go("", "?win");
await page.focus("#composer");
await page.keyboard.press("Control+e");
ok("d Windows: Ctrl+E is a search alias", (await active()).id === "search");
await go("", "?linux");
await page.focus("#composer");
await page.keyboard.press("Control+e");
ok("d Linux: Ctrl+E is not a default (the search alias is Windows-only)", (await active()).id === "composer");
for (const [lay, ch, comma] of [["de", "#", ","], ["fr", "*", ";"]]) {
  await go("", `?win&layout=${lay}`);
  ok(`d ${lay}: Mod+\\ is labelled with the layout's character (Ctrl+${ch}), Settings with Ctrl+${comma}`, await ev(([c, k]) => document.querySelector(".split-btn .tip kbd").textContent === `Ctrl+${c}` && document.querySelector(".split-btn").getAttribute("aria-keyshortcuts") === `Control+${c}` && document.querySelector("#account [data-cmd=settings] kbd").textContent === `Ctrl+${k}`, [ch, comma]));
  await page.focus("#composer");
  await page.keyboard.press("Control+Backslash");
  ok(`d ${lay}: dispatch still matches the physical key`, (await curDest(".drive")) === "design-review");
}
// Final fixes, item 1: reserved chords are compared by what the layout produces. On Linux, AZERTY's Comma
// key types ";", so Settings' Ctrl+, would be Ctrl+; (IBus emoji, Fcitx clipboard): it is dropped there.
await go("", "?linux&layout=fr");
ok("d Linux + AZERTY: Settings lands on reserved Ctrl+; and shows no shortcut", await ev(() => {
  const b = document.querySelector("#account [data-cmd=settings]");
  return b.querySelector("kbd").hidden && !b.hasAttribute("aria-keyshortcuts") && KEYS.settings.length === 0;
}));
ok("d Linux + AZERTY: Ctrl+\\ is unaffected (Ctrl+*)", await ev(() => document.querySelector(".split-btn .tip kbd").textContent === "Ctrl+*"));
await go("", "?linux");
await clearAnnounce();
ok("d rebind refuses a never-bound chord", (await ev(() => rebind("search", ["Mod+Shift+U"]))) === false && /reserved/.test(await announced()));
ok("d rebind refuses Shift alone on a text key", (await ev(() => rebind("mute", ["Shift+M"]))) === false);
ok("d rebind refuses no modifier", (await ev(() => rebind("mute", ["M"]))) === false);
ok("d rebind refuses an editor-local conflict, naming it", (await ev(() => rebind("search", ["Mod+B"]))) === false && /already used by bold/.test(await announced()));
// Item 2: zoom matching.
const zoom = (spec, init) => ev(([s, i]) => !!match(new KeyboardEvent("keydown", i), s), [spec, init]);
ok("d zoom in: Ctrl+= and Ctrl+Shift+= (the Shift + needs is ignored), numpad +", (await zoom("Mod+Plus", { key: "=", code: "Equal", ctrlKey: true })) && (await zoom("Mod+Plus", { key: "+", code: "Equal", ctrlKey: true, shiftKey: true })) && (await zoom("Mod+Plus", { key: "+", code: "NumpadAdd", ctrlKey: true })));
ok("d zoom in: any other extra modifier still refuses", !(await zoom("Mod+Plus", { key: "+", code: "Equal", ctrlKey: true, altKey: true })));
ok("d zoom out: physical Minus and numpad −, never AZERTY's '-' on Digit6", (await zoom("Mod+Minus", { key: ")", code: "Minus", ctrlKey: true })) && (await zoom("Mod+Minus", { key: "-", code: "NumpadSubtract", ctrlKey: true })) && !(await zoom("Mod+Minus", { key: "-", code: "Digit6", ctrlKey: true })));
ok("d reset: Digit0 and numpad 0; tab digits stay top-row only", (await zoom("Mod+0", { key: "0", code: "Numpad0", ctrlKey: true })) && !(await zoom("Alt+#", { key: "1", code: "Numpad1", altKey: true })));
await go("", "?mac&layout=de");
ok("d mac + QWERTZ: ⌘# on the split button", await ev(() => document.querySelector(".split-btn .tip kbd").textContent === "⌘#"));
await go();
await page.keyboard.press("Control+k");
ok("d the palette's Commands stay out of the default list", await ev(() => document.querySelector('[aria-labelledby="g-commands"]').hidden));
await page.keyboard.type("search");
ok("d typing 'search' lists Search messages with its key", await ev(() => !document.getElementById("opt-14").hidden && document.getElementById("opt-14").querySelector("kbd").textContent === "Ctrl+Shift+F"));
await page.keyboard.press("Enter");
ok("d …and Enter focuses the search field", !(await paletteOpen()) && (await active()).id === "search");
await page.focus("#composer");
await page.keyboard.press("Control+k");
await page.keyboard.type("insert link");
await page.keyboard.press("Enter");
ok("d Insert link from the palette acts on the composer it returns to", !(await paletteOpen()) && (await active()).id === "composer" && /Insert link/.test(await announced()));
await clearAnnounce();
await page.click('.tools [aria-label="Insert link"]');
ok("d the document toolbar's link button works by click", /Insert link on the selection/.test(await announced()));
await page.keyboard.press("Control+t");
await page.keyboard.type("link");
ok("d New tab mode never lists Commands", await ev(() => document.getElementById("opt-15").hidden));
await page.keyboard.press("Escape");

/* ===== 13. Owner decision (16 December 2026): Next tab and Previous tab are palette Commands ======== */
const paletteRun = async (query) => {
  await page.keyboard.press("Control+k");
  await page.keyboard.type(query);
  const sel = await ev(() => document.querySelector('.palette [role="option"][aria-selected="true"]')?.id);
  await page.keyboard.press("Enter");
  return sel;
};
await go();
await page.keyboard.press("Control+k");
ok("owner 13 the palette's default list hides Next tab and Previous tab", await ev(() => document.getElementById("opt-16").hidden && document.getElementById("opt-17").hidden));
await page.keyboard.type("tab");
ok("owner 13 typing 'tab' lists both under Commands with their registry keys", await ev(() => { const n = document.getElementById("opt-16"), p = document.getElementById("opt-17"); return !n.hidden && !p.hidden && n.closest('[role="group"]').getAttribute("aria-labelledby") === "g-commands" && n.querySelector("kbd").textContent === "Ctrl+Tab" && p.querySelector("kbd").textContent === "Ctrl+Shift+Tab"; }));
await page.keyboard.press("Escape");
await page.focus("#composer");
ok("owner 13 Next tab from the content selects the next tab", (await paletteRun("next tab")) === "opt-16" && !(await paletteOpen()) && (await curDest()) === "launch-board");
ok("owner 13 …and focus lands on a visible element", await ev(() => document.activeElement !== document.body && document.activeElement.offsetParent !== null));
await page.focus("#composer");
ok("owner 13 Previous tab steps back", (await paletteRun("previous tab")) === "opt-17" && (await curDest()) === "design-review");
await page.focus("#composer");
await paletteRun("previous tab");
ok("owner 13 Previous tab wraps from the first tab to the last logical tab", (await curDest()) === "field-trip");
await go();
await page.focus('.pane:first-of-type .theo-tab .tab-open');
await paletteRun("next tab");
ok("owner 13 from a focused tab button it counts from that button and keeps focus on the strip", await ev(() => document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "field-trip" && !!document.activeElement.closest(".pane:first-of-type .tabs")));
ok("owner 13 the labels follow a rebind", (await ev(() => rebind("nextTab", ["Ctrl+PageDown"]))) === true && (await ev(() => document.getElementById("opt-16").querySelector("kbd").textContent)) === "Ctrl+PgDn");
await page.keyboard.press("Control+t");
await page.keyboard.type("tab");
ok("owner 13 New tab mode never lists Next tab or Previous tab", await ev(() => document.getElementById("opt-16").hidden && document.getElementById("opt-17").hidden));
await page.keyboard.press("Escape");
await go("", "?mac");
ok("owner 13 mac: the labels read ⌃Tab and ⌃⇧Tab", await ev(() => document.getElementById("opt-16").querySelector("kbd").textContent === "⌃Tab" && document.getElementById("opt-17").querySelector("kbd").textContent === "⌃⇧Tab"));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await paletteRun("next tab");
ok("owner 13 in an empty pane Next tab does nothing and focus returns to the Open button", await ev(() => document.querySelector(".pane").classList.contains("empty") && document.getElementById("palette-scrim").hidden && document.activeElement === document.querySelector(".pane-empty button")));

/* ===== 1. Drafts belong to the conversation ======================================================== */
await go();
await page.focus("#composer");
await page.keyboard.type("The legend needs a scale bar");
ok("1 typing a draft enables Send", await sendOn("#composer"));
await page.keyboard.press("Control+k");
await page.keyboard.type("engineering");
await page.keyboard.press("Enter");
ok("1 in place to #engineering: the draft stays with design-review; empty composer, Send disabled", (await inputValue("#composer")) === "" && !(await sendOn("#composer")) && (await curDest()) === "engineering");
await page.keyboard.type("Ship the tile cache");
await page.keyboard.press("Alt+ArrowLeft");
ok("1 Back to design-review restores its draft, and Send is enabled with it", (await inputValue("#composer")) === "The legend needs a scale bar" && (await sendOn("#composer")));
await page.click('#directory-1 [data-dest="engineering"]');
ok("1 a directory click to #engineering restores that conversation's own draft", (await inputValue("#composer")) === "Ship the tile cache" && (await sendOn("#composer")));
await go("#chat-split");
await page.focus("#composer-theo");
await page.keyboard.type("Tile pack at 60 MB?");
await page.click('#directory-1 [data-dest="theo"]');
ok("1 a second tab of Theo's DM shows the same draft (shared, like read state)", (await inputValue("#composer")) === "Tile pack at 60 MB?" && (await sendOn("#composer")) && (await active()).id === "composer");
await page.keyboard.type("!");
ok("1 typing in one tab's composer updates the other tab's (one draft)", (await inputValue("#composer-theo")) === "Tile pack at 60 MB?!" && (await sendOn("#composer-theo")));
const backL = await ev(() => !document.querySelector('header [aria-label="Back"]').disabled);
await page.keyboard.press("F6");
const backR = await ev(() => !document.querySelector('header [aria-label="Back"]').disabled);
ok("1 history stays per tab: the left tab has a back stack, the right tab doesn't", backL && !backR, [backL, backR]);

/* ===== 2. Exact modifier sets in the palette and menus ============================================ */
await go();
let nL = await tabCount(".pane:first-of-type");
d0 = await tabCount(".drive");
await page.keyboard.press("Control+k");
await page.keyboard.type("general");
const sel0 = await ev(() => document.getElementById("palette-input").getAttribute("aria-activedescendant"));
for (const k of ["Alt+Enter", "Control+Alt+Enter", "Alt+ArrowDown", "Control+ArrowDown", "Shift+Escape", "Control+Escape"]) {
  await page.keyboard.press(k);
  ok(`2 ${k} in the palette does nothing (open, selection kept, no tab)`, (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL && (await tabCount(".drive")) === d0 && (await curDest()) === "design-review" && (await ev(() => document.getElementById("palette-input").getAttribute("aria-activedescendant"))) === sel0);
}
await page.keyboard.press("Control+Shift+Enter");
ok("2 Mod+Shift+Enter: a new tab in the other pane, focused", !(await paletteOpen()) && (await tabCount(".drive")) === d0 + 1 && (await curDest(".drive")) === "general" && (await ev(() => document.querySelector(".drive").classList.contains("focused"))));
await page.keyboard.press("Control+Shift+k");
await page.keyboard.type("q3");
await page.keyboard.press("Control+Shift+Enter");
ok("2 Mod+Shift+Enter never reuses: from the right pane, a new Q3 roadmap tab opens in the left one", (await ev(() => document.querySelectorAll('.pane:not(.closed) .tab[data-dest="q3"]').length === 2 && document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "q3")));
await go();
nL = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.click("#opt-10", { modifiers: ["Control"] });
ok("2 Ctrl-click on an option opens a new tab (Launch board is already open)", (await tabCount(".pane:first-of-type")) === nL + 1 && (await ev(() => document.querySelectorAll('.pane:first-of-type .tab[data-dest="launch-board"]').length)) === 2);
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.click("#opt-10", { modifiers: ["Alt"] });
ok("2 Alt-click on an option does nothing", await paletteOpen());
await page.keyboard.press("Escape");
await go("", "?mac");
nL = await tabCount(".pane:first-of-type");
await page.keyboard.press("Meta+k");
await page.keyboard.type("general");
await page.keyboard.press("Control+Enter");
ok("2 mac: ⌃↩ does nothing", (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL);
await page.click("#opt-5", { modifiers: ["Control"] });
ok("2 mac: ⌃-click (a secondary click) does nothing", (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL);
await page.click("#opt-5", { modifiers: ["Meta"] });
ok("2 mac: ⌘-click opens a new tab", !(await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL + 1);
await go();
await page.click(".rail .user");
const on0 = (await active()).text;
for (const k of ["Alt+ArrowDown", "Control+ArrowDown", "Control+End", "Control+Enter", "Shift+Escape"]) {
  await page.keyboard.press(k);
  ok(`2 ${k} in a menu does nothing`, (await ev(() => !document.getElementById("account").hidden)) && (await active()).text === on0);
}
await page.keyboard.press("ArrowDown");
ok("2 plain ↓ still moves", /^Away/.test((await active()).text));
await page.keyboard.press("Escape");
await page.click(".rail .user");
await page.keyboard.type("set a", { delay: 40 });
ok("8 I-4 type-ahead: Space inside a live prefix is part of it ('set a' → Set a status message), the menu stays open", /^Set a status message/.test((await active()).text) && (await ev(() => !document.getElementById("account").hidden)));

/* ===== 3. Palette dismissal: press and release both on the scrim =================================== */
await go("#palette");
await page.keyboard.type("field trip");
const pf = await center("#palette-input");
await page.mouse.move(pf[0] + 60, pf[1]);
await page.mouse.down();
await page.mouse.move(700, 860, { steps: 6 });
await page.mouse.up();
ok("3 a drag that starts in the field and ends on the scrim never closes the palette", await paletteOpen());
const opt = await center("#opt-9");
await page.mouse.move(700, 860);
await page.mouse.down();
await page.mouse.move(opt[0], opt[1], { steps: 6 });
await page.mouse.up();
ok("3 a press on the scrim released over the dialog doesn't close it either", await paletteOpen());
await page.mouse.click(700, 860);
ok("3 a press and release both on the scrim closes it", !(await paletteOpen()));
