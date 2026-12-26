# Design audit: 01b → 01c Ember Loam (refined)

Source: `01b-ember-loam-icon-rail.html`, which is unchanged.
Output: `01c-ember-loam-refined.html`.

Screenshots are in `shots/`, rendered at 1440×900 in headless Chromium:

| Screenshot | State |
|---|---|
| `01c-ember-loam-refined.png` | Default |
| `-switcher.png` | `#switcher` |
| `-palette.png` | `#palette` |
| `-chat-split.png` | `#chat-split` |
| `-account.png` | `#account` |

The palette, type and identity are kept as fixed. So are the feature rail, the simple switcher, Chat as a tab, and tabs with split panes.

## The one rule behind most changes

Ember now has two jobs:

- **Focus.** It marks where the keyboard is: the line over the focused pane's tabs, and the focus ring.
- **For you.** It marks what is addressed to you: count badges and the New line.

Everything else that was Ember became graphite. That covers selection, the rail tile, pressed toggles, other people's mentions, reactions, reply links, the send button and the monogram of the current server.

In 01b, Ember appeared in about 14 places in the left 800px, with 5 different meanings. In 01c every Ember mark is either focus or "for you".

## Change table

Problem types:

- **Slop**: decoration, redundancy, or template habit.
- **Std**: a platform or WCAG standard.
- **UX**: findability, ownership or semantics.

### Focus and panes

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 1 | Focused pane `border-right: 2px accent` | UX: the line sat on the shared divider, so it read as the Drive pane's left edge. It was also fixed to the right side. | Nielsen #4 (consistency). Gestalt common region. Fluent 2: one focus indicator per surface. | Removed. Focus is now a full-width 2px `pane-focus` line across the top of the focused pane's tab strip. The active tab joins the content and uses `text`. The unfocused pane has no line and muted labels. |
| 2 | Divider hover/drag bar in Ember | UX: identical to focus. | Nielsen #4. WCAG 1.4.11 (the state must be distinguishable). | The divider is a neutral 1px `border` line with a 12px hit area. Hover, focus and drag show a 4px `control` bar. |
| 3 | 4px Ember tab rule, `accent-soft` tab fill, and an `accent-soft` inset on the tab strip | Slop: three Ember layers said the same thing. | "Spend boldness in one place." | Replaced by the single 2px pane line from row 1. I didn't add a second rule on the active tab: it would sit on the same pixels and add nothing. |
| 4 | `.hovered` message | UX: a state shown only for the screenshot. | BRIEF rule 5 requires it. | Kept, and marked in a source comment as the pointer's resting position. It also explains the thread line to the roadmap comment. |

### Rail and title bar

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 5 | Rail selected state: Ember icon on an `accent-soft` tile | UX: it competed with pane focus, putting four Ember marks in the left 300px. | Council #2. Fluent 2 nav rail: the selected item uses a neutral fill and an indicator. | Selected is now a neutral `surface-3` tile with a `text` icon and a 2px `text` notch at the rail edge. It is no longer listed as a signature move. |
| 6 | Rail click behaviour | UX: undefined, and 01b said "other features replace the entire tab". | Nielsen #3 (user control). Browser convention: Ctrl-click or middle-click opens a new tab. | Specified in the header comment. See "Rail click behaviour" below. |
| 7 | Chat, Board and Notes glyphs | Slop: three look-alike rounded rectangles with lines. | Nielsen #6 (recognition over recall). | Redrawn. Chat is two overlapping bubbles. Board is two columns of cards. Notes is a page with a folded corner. |
| 8 | Meetings "starting soon" dot in `idle` | UX: the same color as "away". | BRIEF rule 7 (presence colors). Nielsen #4. | Replaced by a 20px `secondary` disc with a clock glyph. The tooltip and name say "Roadmap sync at 11:00". |
| 9 | Permanent Drive tooltip demo, and the 36px `.dms` margin it caused | Slop: a state shown only for the screenshot, which also caused a layout hack. | WCAG 1.4.13 (content on hover or focus). | Removed. See "Tooltips" below. |
| 10 | Settings gear in the rail | Slop: rail clutter for a daily-rare action. | Fitts: keep the rail for frequent targets. Slack, Discord and Teams put settings in the account menu. | Moved to the account popover, with Ctrl+, (HIG: ⌘,). |
| 11 | No in-call controls outside the channel | UX: you couldn't mute while working in Drive. | Council #9. Discord and Teams persistent call bar. Fitts: always in the same corner. | Added a rail call group in `call` green: return-to-call with a tabular 12:48 timer, Mute (Ctrl+Shift+M) and Deafen (Ctrl+Shift+D), all 44px targets. It appears only during a call. |
| 12 | The avatar did nothing | UX: no status picker. | Council #9. | Added an account popover (`#account`). See "Account popover" below. |
| 13 | "Aulora" wordmark and divider in the title bar | Slop: a redundant label that cost 100px. | HIG / Fluent 2 title bars: an app glyph is enough in a single-window app. | Kept the mark, dropped the wordmark. The Aulora mark is still there, as identity rule 11 requires. |
| 14 | Notifications bell | Slop: a third place for the same unread state (rail, server button, bell). | Nielsen #8 (minimalism). | Removed. The palette's empty state lists unread conversations first, with their counts. |
| 15 | Server button | UX: no hint that other servers had activity. | Council #4. | It now has a count (2 mentions on North Bay) or a dot (plain unread only). The accessible name is "Ridgeline Studio, switch server. Other servers: 2 mentions, more unread". The monogram is graphite. |
| 16 | Switcher | Slop: a redundant "Switch server" heading, the Ctrl+K hint claimed the palette's key, and the current server was in Ember. | Council #3 and #4. WAI-ARIA menu pattern. | The heading is removed, and the server is a `menuitemradio` marked with a check. North Bay shows a count badge, Open Trail a dot. "Add server" became "Join or create a server". The footer row hands off to the palette with Ctrl+K. |
| 17 | Search field | UX: no shortcut, and Ctrl+K was ambiguous. | Council #3. Ctrl+Shift+F is the "search everywhere" convention in Slack, VS Code and Teams. | The field shows a "Ctrl+Shift+F" hint and has `aria-keyshortcuts`. |
| 18 | Forward button | Slop: it looked active with no forward history. | Nielsen #1 (status visibility). | Shown as disabled. |

### Palette and shortcuts

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 19 | Ctrl+K | Std: it hijacked "insert link", the standard in Docs, Word and Notion, and the global handler always called `preventDefault`. | Council #3. Platform shortcut conventions. | Ctrl+K now opens the jump palette (`#palette`): type-to-filter over Conversations, Documents and Servers, with arrow and Enter navigation. Inside a field that formats text, the handler returns without `preventDefault`. See "Shortcuts" below. |

### Unread semantics and tabs

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 20 | Unread semantics | UX: the Chat badge said 3, but the rows showed a dot, 2 and 1. GitHub's badge was graphite while other counts were Ember. | Council #5. Nielsen #4. | One rule everywhere. See "Unread rule" below. |
| 21 | Tab titles | Slop: a redundant "Chat ·" prefix. | Council #7. HIG: titles name the content. | Channel tabs show a # icon and "design-review". DM tabs show an avatar with presence and the name. Drive tabs use the Drive glyph. A tab's count sits in its close slot, and on hover the close ✕ replaces it. |
| 22 | "All tabs" overflow | — | — | A chevron (the Chrome and Firefox convention). I tried a folder glyph and rejected it because it read as "Files". |

### Chat directory and conversation

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 23 | Directory heading "Chat & Calls" | Slop: it repeated the tab and the rail. | Council #7. Nielsen #8. | Replaced with a "Find a conversation" filter field. Its 48px header lines up with the conversation header. |
| 24 | Directory toggle | UX: the button floated and jumped position between states. | Nielsen #4. Fitts: a stable target. | It is now the first control in the conversation header and stays put whether the list is open or closed. |
| 25 | Directory behaviour with two Chat panes and narrow panes | UX: undefined. | Council #7. | Only the first Chat pane starts expanded, and collapse state is remembered per pane (JS). The directory auto-collapses when the conversation would be narrower than 520px. Shown in `#chat-split`: the right pane is 616px, below 224 + 520, so it opens collapsed. |
| 26 | Selected row in `accent-text` | UX: an Ember selection. | Rule 5. | Now `surface-3` with `text` in 600 weight. Unread rows are `text` in 700, so they differ in two ways from muted 500 rows. |
| 27 | Section headers ("Channels", "Direct messages") | — | Kept: they carry the collapse affordance and the add action. | The `+` actions got real names: "Browse or create channels" and "New message". |
| 28 | Call band | Slop: an avatar cluster with no names. UX: "Join call" while you were already in the call. | Nielsen #1 and #2. | Now reads "You're in the call with Mira and Theo · 12:48 · Leave call". Names replace faces. Leave is outlined, not red, because leaving is reversible. |
| 29 | Reply row avatar cluster and chevron | Slop: filler faces. | Nielsen #8. | Now just "4 replies" and "Last reply 10:22 AM" as one button. |
| 30 | Pressed reaction in Ember, and "4 replies" in `accent-text` | UX: Ember spent on your own actions. | Rule 5. | Pressed reactions use `surface-3` with a `text-muted` border (6.9:1 non-text contrast). Replies use `text`. |
| 31 | @Nina mention in Ember | UX: someone else's mention looked like yours. | Unread rule. | Flat `surface-3` with no padding or radius (BRIEF rule 8). A mention of *you* would be Ember. |
| 32 | Composer | Slop: a fake caret drawn as a border-left, a 2px glow ring on top of a border, a voice-note mic that looked like the call mic, a divider, and an Ember send button that was active on an empty draft. | WCAG 2.4.7, plus 2.4.13-style focus appearance. Nielsen #5. | The real focus is a 2px Ember frame drawn on the composer (1px border plus a 1px ring) at 7.1:1. The inner input draws no outline. The voice mic and divider are removed. Send is disabled until there is text. |
| 33 | Message density | UX: uniform 12px padding flattened the rhythm. | Gestalt proximity. | 8px inner padding plus an 8px gap between messages, so the name, body and attachments group tighter than neighbouring messages. |

### Drive pane

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 34 | Drive header "Drive › Q3 roadmap" | Slop: the title appeared three times (tab, breadcrumb, H1). | Nielsen #8. Information scent. | The breadcrumb now shows where the file lives: "Drive › Planning". |
| 35 | Drive toolbar "Align left" pressed | Slop: a default shown as an active toggle. | BRIEF rule 9: only active formats. | Alignment removed. Bold is pressed because the selection, "without a signal", is bold. That selection is drawn in the unemphasized `rule` grey, the HIG treatment for inactive selection in an unfocused view. Toggles use `aria-pressed`, and the Link button advertises Ctrl+K. |
| 36 | Drive footer "Page 1 of 1" | Slop: filler for a block document. | Nielsen #8. | Removed. "Saved to Drive" became "Saved", since the context is already Drive. |
| 37 | Header and toolbar spacers (`.spacer`) | Slop: divider soup. | — | Down to two toolbar group separators (history, block style, inline). The title bar, members and composer dividers are gone. |

### Visual system

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 38 | Radii (4, 8 and 12 in mixed use) | Slop: one radius everywhere, or random ones. | Craft floor: radius follows hierarchy. | Two tokens: `radius-s` (4px) for controls, fields, tooltips and the page, and `radius-m` (8px) for popovers, rail tiles, attachments and pills. Badges are fully round pills. |
| 39 | Shadows | Slop: shadow plus border soup. | Craft floor: declare elevation once. | Shadows only on floating layers (popovers, action bar, palette, the overlay directory) and the paper page. In-flow surfaces use borders only. |
| 40 | Presence | Std: no do-not-disturb state, and offline only in the directory. | BRIEF rule 7. | Four shapes: filled (online), crescent (away), bar (do not disturb), ring (offline or invisible). All four appear in `#account`. |
| 41 | Targets | Std: some icon buttons were below 24px. | WCAG 2.5.8 (24×24 minimum). | Icon buttons are 28px, tab close is 24px, rail items are 44px, and palette and menu rows are 36–40px. |

### Rail click behaviour (row 6)

- A click focuses the most recent tab of that feature, in whichever pane holds it.
- If the feature has no open tab, a click opens its last-used view as a new tab.
- A click never replaces another feature's tab.
- Ctrl-click or middle-click opens a new tab. Shift-click opens in the other pane.
- Ctrl+1 to Ctrl+7 select features in rail order (the Teams convention).

### Tooltips (row 9)

- They appear only on real `:hover` or `:focus-visible`, so nothing is shown in a static screenshot.
- They are children of their button, with a bridge across the 8px gap, so the pointer can move onto them (hoverable).
- Esc dismisses them until the pointer or focus moves (dismissible).
- They show the shortcut, for example "Chat Ctrl+1".

### Account popover (row 12)

- Your name, plus "Set a status message".
- A status radio group with shape-coded presence: Online, Away, Do not disturb, Invisible.
- Microphone and speaker device rows.
- Settings (Ctrl+,) and Sign out.

### Shortcuts (row 19)

- **Ctrl+Shift+K** opens the palette everywhere.
  - I chose it over Ctrl+P because Ctrl+P is Print in the Drive editor.
  - It keeps the K mnemonic.
- **Ctrl+T** opens the palette in new-tab mode.
- **Refinement of council #3:**
  - Plain single-line fields (search, the directory filter) still open the palette on Ctrl+K. They have no link action to protect, and a dead key there would be worse.
  - The chat composer counts as a formatting field. Ctrl+K inserts a link there, as in Teams, and Slack and Discord users get Ctrl+Shift+K.
- **The empty palette** is the "jump to unread" surface. Its footer teaches Enter, Ctrl+Enter (new tab), Shift+Enter (other pane) and Esc.

### Unread rule (row 20)

- **Ember count badge**: something addressed to you, meaning a mention, a DM message or a review request.
- **Graphite dot**: new activity without anything addressed to you.
- **Aggregates** show the count if any count exists, and otherwise a dot.
- **Chat rail**: 3 = engineering 2 + Theo 1. It is the server-wide total, whether or not a Chat tab is open. In `#chat-split`, Theo's DM is on screen, so it counts as read and the total drops to 2.
- **GitHub**: its 2 review requests count as "for you", so that badge is Ember too.
- **Accessible names** spell the state out, for example "Chat, 3 mentions and direct messages, more unread" and "North Bay, 2 mentions".

## Kept on purpose

- **The thread line** from Theo's message to the roadmap comment. It links cause to effect across panes, and it is the one moment of character.
- **The Ridgeline cover illustration.** It is user content in the document, not chrome decoration.
- **The call waveform** on the #design-review row, the call band and the rail timer. It is one live-state glyph that means "audio is live here", used in three places.
- **The two co-editor avatars in the Drive header.** Real presence, named in the accessible label. Nina's live cursor in the table matches.
- **The member count "12" and Pinned** in the channel header. They are frequent and cheap, and everything else is in More.
- **"Mira is typing…"** It is live state, not microcopy filler.
- **The New line in Ember.** "Where you left off" is addressed to you.
- **The Space Grotesk display face.** It is pinned by the fixed identity. The detector flags it as an overused font, and the brief overrides that.
- **Full-height tab buttons and fixed-height bars.** The detector reports "cramped padding" on 15 bar and tab containers. These are fixed-height app chrome bars with vertically centred contents, so the warning is a false positive. Every text box has at least 8px horizontal inset.

## BRIEF.md verification

### Tokens

- Every UI color is a custom property on `:root`.
- A grep for raw hex inside `<style>` outside `:root` returns nothing. Hex appears only in illustration SVG symbols.
- New proposed tokens: `danger`, `scrim`, `pane-focus`, and two radius tokens. `tab-active-focused` and `tab-active-unfocused` are retired.

### Font sizes: 6

| Token | Size | Used for |
|---|---|---|
| `tiny` | 12px | Labels, meta, tabs, badges |
| `ui` | 14px | Base UI text |
| `copy` | 15px | Messages, composer, palette field |
| `head` | 18px | Pane titles |
| `sub` | 20px | Document H2 |
| `title` | 36px | Document H1 |

No other `font-size` values exist; I checked with grep.

### Weights

- Static 400, 500, 600 and 700 only.
- DM Sans 400/500/600/700 and Space Grotesk 700, both SIL OFL 1.1.
- There are no variable axes and `font-synthesis: none`.

### Spacing

- Spacing uses the 4px scale `--s1` to `--s16`.
- The remaining literal px values are 1px hairlines, 2px strokes (focus, notch, status ring), the 1440×900 body, and the scale definitions themselves.

### Contrast (WCAG 2.2 AA, computed)

| Pair | Ratio | Requirement |
|---|---|---|
| `text` on `chat` (body) | 14.55 | 4.5 |
| `text-muted` on `surface-2` (worst muted text) | 6.91 | 4.5 |
| `text-muted` on `bg` (tab labels, kbd hints) | 8.34 | 4.5 |
| `rail-text` on `chat` (unfocused active tab) | 9.07 | 4.5 |
| `on-accent` on `accent` (badge numerals) | 8.16 | 4.5 |
| `accent` on `chat` (New label, focus ring) | 7.59 | 4.5 / 3 |
| `accent` on `surface-2` (composer focus frame) | 7.11 | 3 |
| `control` on `surface-1` (search field border) | 4.63 | 3 |
| `control` on `surface-2` (composer border) | 4.14 | 3 |
| `control` on `bg` (filter field border) | 5.00 | 3 |
| `secondary-text` on `call` (call band) | 9.16 | 4.5 |
| `secondary` on `call` (Leave border) | 7.86 | 3 |
| `ink` on `paper` (document) | 13.06 | 4.5 |
| `ink-muted` on `paper` (byline, checkbox border) | 5.94 | 4.5 / 3 |
| `ink-muted` on `shade` (table header) | 5.41 | 4.5 |
| `ink` on `rule` (inactive selection) | 10.59 | 4.5 |
| `paper` on `editor` (remote cursor label) | 6.19 | 4.5 |
| `editor` on `paper` (focus ring on paper) | 6.19 | 3 |
| `text` on `surface-1` (unread dot, non-text) | 15.26 | 3 |
| `idle` / `danger` / `text-muted` on `surface-2` (presence shapes) | 9.16 / 6.66 / 6.91 | 3 |

### Focus

- Global `:focus-visible` is a 2px `focus` outline with a 2px offset. On paper it switches to `editor`.
- Fields draw focus on their frame.
- Tab and message focus are inset.

### Effects

- A grep for `backdrop-filter`, `mix-blend`, `blur(`, `filter:`, `font-variation`, `vh`/`vw`/`dvh` returns no hits. The one match is the `.filter` class name.
- The palette scrim is a flat `#0b0c0eb3` fill.
- Everything else is solid fills, 1–2px strokes, rounded rects, and one soft offset shadow per floating layer.

### Interactions shown in frame

- A hovered message with its action bar.
- A collaborator's live cursor ("Nina", on Jul 12).
- The focused composer.
- A pressed reaction (heart 6).
- In other states: the open switcher, the palette, and the account popover.

# 01c → 01d Ember Loam

Source: `01c-ember-loam-refined.html`, which is unchanged.
Output: `01d-ember-loam.html`.

Screenshots are in `shots/`, rendered at 1440×900 in headless Chromium:

| Screenshot | State |
|---|---|
| `01d-ember-loam.png` | Default: left pane focused, pointer resting on Theo's grouped line, thread drawn |
| `01d-switcher.png` | `#switcher` |
| `01d-palette.png` | `#palette`, empty state, For you first |
| `01d-chat-split.png` | `#chat-split`: Theo read, New line in the unfocused pane, voice message |
| `01d-chat-split-list.png` | `#chat-split-list`: right directory as an overlay, toggle on top, right pane focused |
| `01d-account.png` | `#account`, with the Show server list switch |
| `01d-focus-right.png` | `#focus-right`: everything that marks focus has moved to the Drive pane |
| `01d-compose-menu.png` | `#compose-menu`: composer + menu with Record a voice message |
| `01d-server-list.png` | `#server-list`: the optional server column |
| `01d-mac-palette.png` | `?mac#palette`: macOS shortcut labels |

The layout, palette, type, identity, feature rail, simple switcher, Chat tab and split panes are unchanged.

## The rule behind most changes

01c fixed what Ember means. 01d makes sure each signal has exactly one owner on screen:

- **One focus.** Focus moves as a set: line, active tab, rail tile and accessible label.
- **One number per fact.** A count appears where the fact lives. Elsewhere it shows as a pip or as an aggregate.
- **One shape per meaning.**
  - Five bars means live audio.
  - A ring in the gutter means "linked".
  - A folded paper corner means "a document".
  - Stacked tiles means "other servers".

## Change table (01d)

Problem types are as in 01b → 01c: **Slop**, **Std**, **UX**, and now **Bug** for script or spec defects.

### A. Interaction and spec bugs

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 1 | Pane focus | Bug: `.focused` and "Left pane, focused" were hard-coded, so clicking the Drive pane gave two focus signals. | WCAG 2.4.7 and 4.1.2. Fluent 2: one focus indicator. | `focusin` and capture-phase `pointerdown` set the focused pane. One function moves four things as a set: the Ember line, the active-tab text colour, the rail's `aria-current="page"` tile, and the pane's aria-label. The document selection switches between `selection` (focused) and `rule` (unfocused). F6 cycles panes. Shown in `#focus-right`; tested by clicking, F6 and rail clicks. |
| 2a | `#search` id | Bug: the SVG symbol and the input both had `id="search"`, so Ctrl+Shift+F focused the symbol. | HTML unique ids. | All icon symbols are prefixed `i-` (utility) or `f-` (feature). Tested: Ctrl+Shift+F focuses the field. |
| 2b | Palette options | Bug: filtered options stayed visible because `display:flex` beat `hidden`. | WAI-ARIA combobox. | Global `[hidden]{display:none !important}`. Tested: "zzz" hides every option and shows the empty message. |
| 2c | Palette Enter and modal containment | Bug: Enter did nothing, and Tab escaped the `aria-modal` dialog. | WAI-ARIA dialog (modal) pattern. | Enter opens the option, Mod+Enter opens it in a new tab and Shift+Enter in the other pane. Focus goes to the target, or returns to where you were, and an `aria-live` status announces it. While the palette is open, the header, main and popovers are `inert` and Tab stays on the field, which is the dialog's only tab stop because options use `aria-activedescendant`. |
| 2d | Ctrl+K in rich fields | Spec gap. | Platform editor conventions. | Stated in the header: link insertion belongs to the native rich-text component. The global handler returns without `preventDefault` and implements nothing. Mod+Shift+K reaches the palette from any field. |
| 3 | macOS shortcut map | Std: Cmd+1…7 for the rail collided with Cmd+1…9 for tabs. "Ctrl = Cmd" would also have made Ctrl+Tab into Cmd+Tab. | Apple HIG keyboard shortcuts. Cocoa text bindings (⌃K = kill line). | The header has a three-column table: action, Windows/Linux, macOS. The rail is ⌥⌘1…7, tabs are ⌘1…9, and ⌃Tab stays ⌃Tab. The code uses `mod = isMac ? metaKey : ctrlKey`. Labels and `aria-keyshortcuts` come from one `data-keys` spec per control (`Meta+…` on macOS, `Control+…` elsewhere), and `?mac` forces macOS rendering. The ⌘⇧⌥⌃↩ glyphs fall back to a 5-glyph Noto Sans Symbols 2 subset (OFL), since DM Sans has none. Tested: on `?mac`, Ctrl+K in a field doesn't open the palette and ⌘K does. |
| 4 | Server shortcut | Std: Ctrl+Alt is AltGr on Windows, and German AltGr+7…0 types `{ [ ] }`. | Windows keyboard layouts. | Now Ctrl+Shift+1…9 on Windows/Linux, and ⌃⌘1…9 on macOS, because ⇧⌘3–5 are system screenshots. The handler drops every event carrying `AltGraph`, ignores unmodified printable keys, and matches digits by `KeyboardEvent.code`. Tested: Ctrl+Alt+2 does nothing and Ctrl+Shift+2 switches. |
| 5a | 520px auto-collapse | Bug: the rule existed only in the comment. | Responsive container rules. | A `ResizeObserver` on each chat view collapses the directory whenever `width − 224 < 520`. Tested in `#chat-split` (right pane 616 → overlay) and `#server-list` (left pane 760 → stays open). |
| 5b | Remembered state | Bug: it was written to localStorage but never read. | Nielsen #3 and #6. | Read on load per pane, with defaults of open in the first Chat pane and closed elsewhere. Tested: a stored `0` loads collapsed. Each localStorage access is wrapped in try/catch. |
| 5c | Overlay covered its own toggle | UX: the overlay sat on top of the button that would close it. | Fitts: a stable target. Nielsen #3. | The toggle sits at z 4 above the overlay, in the same place, and the overlay's header indents 48px to leave room. Opening the overlay moves focus to its filter. Esc and an outside click also close it, returning focus to the toggle. Tested with `elementFromPoint` at the toggle's centre. |
| 6 | Tooltips | Std: `aria-hidden` tips that no button referenced. | WAI-ARIA tooltip pattern. WCAG 1.4.13. | Each tip has an id, `role="tooltip"` and no `aria-hidden`, and its button has `aria-describedby`. That covers 17 tips: rail, call group, elsewhere stack and server list. The rail uses `aria-current="page"`. Tested across all tips. |
| 7 | Target sizes | Std: the comment anchor was 20×20, the divider hit area 12px, and checkboxes 16×16 with labels you couldn't click. | WCAG 2.5.8 (24×24). | The anchor is 24×24 and the divider hit area 24px wide, still drawing a 4px bar. Each checklist item is one `role="checkbox"` row, 32px tall, with the 16px box drawn inside. Click or Space toggles it. Tested: no visible target is under 24px, and clicking the label text toggles the box. |
| 8 | Theo's DM row | Bug: it had a count but wasn't bold. | Unread rule. | `.unread` is toggled by the same function as the count, in both directories. |
| 9 | Presence cutouts | Bug: the cutout was hard-coded to `surface-1`, so it was wrong on the rail, tabs, popovers and hover rows. | BRIEF 7 (shape-coded presence). | New `--status-cutout` token, set per context: rail, tab strip, current tab, conversation, row hover, selected row, popover, popover hover and selected palette option. The ring, crescent and bar cut-outs now always match the surface behind them. |
| 10 | Read semantics | UX: "visible" alone isn't read. | Slack and Teams read receipts. | A conversation is read when it is visible in some pane and the window has OS focus (`document.hasFocus()`, re-checked on window `focus`). Pane focus doesn't matter. Theo's DM shows the New line on first view in the unfocused right pane. |
| 11 | BRIEF nits | Std: an off-scale `outline-offset: -3px` and two inline styles. | BRIEF 3 and 13. | -2px. `.push-end` and `.sprite` classes. The file has 0 `style=` attributes. |

### B. Information restored

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 12 | For you | UX: removing the bell left thread replies, reactions to your messages, @here and review requests with no home, and the Chat rail count with no click-through. | Nielsen #1 and #6. Linear, GitHub and Discord inbox. | "For you" is the first directory row, with the Chat total (4 = engineering 2 + Theo 1 + Mira's reply to your thread 1). It is also the first section of the empty palette, which lists those three plus reactions to your message (listed, never counted) and GitHub review requests. The rail and For you always match because one is the door and the other the room. |
| 13a | Tab counts | Slop: Theo's 1 showed twice in one pane, on the tab and on the row. | "One number per fact per screen." | When the row is visible in the same pane, the tab shows an 8px Ember pip in the close slot. The accessible name still says "1 direct message". Tabs never show the graphite dot, so pip and dot never sit side by side. |
| 13b | Server-button count | UX: a number on the current server's button read as this server's count. | Gestalt similarity. Nielsen #2. | The switcher button carries no number. A separate 32px stacked-tiles button sits left of the RS monogram, with the count or dot, the tooltip "North Bay: 2 mentions / Open Trail: new activity", and its own accessible name. It opens the switcher. |
| 14a | Who's speaking | UX: the call band named people but not the speaker. | Nielsen #1. Teams and Discord speaking indicators. | The band reads "with Mira [waveform] and Theo". The waveform animates bar heights only, stops under `prefers-reduced-motion`, and is named "speaking". The band's redundant leading waveform is gone. |
| 14b | Reply row | Slop to UX: 01c's "4 replies" hid who was talking. | Information scent. | "4 replies from Theo, Nina and Liv, last reply 10:22 AM", with names instead of faces and at most 3. |
| 14c | Rail call group | UX: you could mute from anywhere but not leave. | Teams and Discord persistent call controls. | Added Leave (hang-up glyph, tooltip, 44px). It stays `secondary-text`, not red, because leaving is reversible. |
| 15 | Show server list | UX: it existed only in a comment. | Nielsen #6. | A `menuitemcheckbox` switch in the account popover (graphite, not Ember), persisted to localStorage. `#server-list` shows the result: a 56px monogram column with counts, dots, tooltips and server shortcuts. The elsewhere stack hides while the column is on. |
| 16 | Voice messages | UX: dropped in 01c along with the ambiguous mic. | Slack, WhatsApp and Teams voice clips. | Composer + is now an "Add to message" menu: Upload a file, Share from Drive, Record a voice message. The record glyph is a record dot plus three waveform bars. The plain mic is used only for call mute and the microphone device row. Playback appears in Theo's DM. |
| 17 | Meetings "soon" | UX: a green disc in the presence slot read as "online". | BRIEF 7. Gestalt similarity. | No corner marker. The Meetings glyph itself swaps to a "starting soon" version, with clock hands in the camera body, drawn in `secondary-text` (13.2:1 on rail). The tooltip and name say "Roadmap sync at 11:00". |

### C. Distinctly Aulora

| # | Element | Problem | Standard or heuristic | Action |
|---|---|---|---|---|
| 18a | Message list | Slop: a Slack-default list with a repeated avatar per message and the time after the name. | Gestalt proximity. Field-notebook vernacular. | A field log with a 48px tabular time gutter (12px, `tabular-nums`), the avatar and the body. Same-author messages within 5 minutes group: Theo's 10:24 head and 10:25 line. Grouped lines show their time only on hover or focus. The full time is in `datetime` and the accessible name. |
| 18b | Action bar | Slop: a floating card with a shadow. | Craft floor: declare elevation once. | A flat 28px `surface-3` strip docked flush into the row's top-right corner, with only its bottom-left corner rounded (`radius-s`), no border and no shadow. Three actions, four on your own messages. Known trade-off: on grouped lines it can cover the last ~90px of the first line, as Slack's toolbar does. It shows only on hover or focus. |
| 19a | Attachments | Slop: a dark generic file card. | Brand object: paper. | File slips are `paper` with `ink` text (13.1:1). The top-right corner is folded along the mark's 2:1 leg angle: an 8×16 flap in `rule` plus a cut in the surface behind it. The document page gets the same fold at 16×32. |
| 19b | Sheets on the loam | Considered, rejected. | — | A top-left radius on each pane's content is hidden whenever the first tab is active, which is the common case, because that tab joins the sheet at exactly that corner. Otherwise it notches the tab. The fold on paper carries the "sheets on a desk" idea instead. |
| 20 | Thread lines | UX: the 01c thread was one static SVG fixed to the anchor. | Gestalt connectedness. | A system. Any message that references something gets an 8px `thread` ring in the gutter (5.3:1 on chat). Hovering or focusing either end draws a cubic from the row's right edge to the anchor on an overlay below the action strip, fills the ring, and highlights the other end: an `ink-muted` ring on the anchor (5.65:1), or the row band. With the document closed (`#chat-split`), the ring stays as a "linked" mark and nothing is drawn. Redrawn on resize, pane changes and font load. |
| 21 | Waveform | Slop: three slightly different wave glyphs. | One shape per meaning. | One definition: five 2px bars at 6:12:16:10:6, square ends, 2px gaps. It's used on the active channel row, the rail's return-to-call, the speaking indicator and the record glyph. Voice playback uses the same bar width, gap and height set across 46 bars, played in `text` and remaining in `control` (4.4:1). |
| 22 | Feature icons | Slop: mixed stock-style glyphs, and a Drive that read as a 3D prism. | One icon language (BRIEF 10). | One custom set on a 20px grid with 2px steps, 1.75 stroke, square caps, mitred joins and 2-unit corners (radius-s at icon scale; a literal 4 turns 12px shapes into pills). The mark's 2:1 diagonal appears in the chat tail, the Notes fold, the cut corners of two Board cards and the Drive folder tab. Drive is a folder: I tried a tray with a sheet first and it read as a printer. GitHub is the standard single-colour outline mark. Utility icons keep round caps on a 24 grid. |

## BRIEF.md verification (01d)

### Contrast (01d, WCAG 2.2 AA, computed)

Every 01c pair still holds. These are the new pairs:

| Pair | Ratio | Requirement |
|---|---|---|
| `text-muted` on `chat` / `surface-2` (gutter times) | 7.37 / 6.91 | 4.5 |
| `thread` on `chat` / `surface-2` (tick ring, thread line) | 5.33 / 4.99 | 3 |
| `ink-muted` on `highlight` (anchor hot ring) | 5.65 | 3 |
| `rail-text` on `surface-3` (action strip icons) | 7.05 | 3 |
| `accent` on `bg` (tab pip) | 8.58 | 3 |
| `text-muted` on `rail` (elsewhere stack) | 8.57 | 3 |
| `secondary-text` on `rail` (Meetings soon glyph) | 13.19 | 3 |
| `ink` on `paper` (slip name) | 13.06 | 4.5 |
| `ink-muted` on `paper` (slip meta) | 5.94 | 4.5 |
| `text` on `surface-2` (played bars) | 13.63 | 3 |
| `control` on `chat` (unplayed bars) | 4.42 | 3 |
| `secondary` on `call` (speaking waveform) | 7.86 | 3 |
| `text` on `call` (speaker name) | 11.76 | 4.5 |
| `control` on `surface-2` (switch off border) | 4.14 | 3 |
| `text` on `surface-2` (switch on track) | 13.63 | 3 |
| `ink` on `selection` / `rule` (focused / unfocused doc selection) | 11.54 / 10.59 | 4.5 |
| `ink` on `shade` (checklist row hover) | 11.91 | 4.5 |

My first anchor hot ring used `thread` on `highlight` and measured 2.49, so I replaced it with `ink-muted`. The fold flap (`rule` on `paper`, 1.23) is decorative; the fold's shape is drawn by its cut, in the dark surface.

### Font sizes: 6 (01d)

- The sizes are 12, 14, 15, 18, 20 and 36, all as tokens.
- There are 35 `font-size` and `font:` declarations, and every one uses a token or `inherit`.
- The copy line box (22px) is a named type metric, `--copy-line`, shared by the time gutter.

### Weights (01d)

- `font-weight` uses 400 ×3, 500 ×8, 600 ×20 and 700 ×2, plus 3 `font:` shorthands at 700.
- Fonts load at static 400/500/600/700 (DM Sans) and 700 (Space Grotesk).
- There are no variable axes, and `font-synthesis: none` is set.

### 24px targets

- An automated check over every visible button, checkbox, option and separator in the default state found 0 under 24×24.
- The smallest interactive sizes:
  - 24: tab close, comment anchor, divider hit area.
  - 28: toolbar and strip buttons.
  - 32: elsewhere, play, checklist rows, search, filter.
  - 36: palette rows.
  - 40: menu rows, server list.
  - 44: rail.

### Browser-only effects

- A grep for `backdrop-filter`, `mix-blend`, `blur(`, `filter:`, `font-variation` and `vh`/`vw`/`dvh` returns no hits. The one match is the `.filter` class name.
- `clip-path` appears once, in `.sr-only`, the visually-hidden live region. It isn't a drawn effect, and in Rust it maps to an AccessKit announcement.
- The fold uses a hard-stop `linear-gradient`, which is two triangles and nothing blended.
- `inert` is the browser's modal containment. In the app, the palette layer owns focus.
- The only motion is the speaking bars' `scaleY`, which is off under reduced motion.

### Tokens and spacing

- No raw hex appears in `<style>` outside `:root`.
- New tokens: `status-cutout`, `row-bg` and `copy-line`.
- The remaining literal px values are:
  - 1px hairlines and the switch-knob inset;
  - 2px strokes;
  - the 1440×900 body and the thread overlay sized to it.

### Detector

- `impeccable detect` reports the same 15 "cramped padding" hits on fixed-height app-chrome bars as 01c, plus the pinned Space Grotesk.
- It flags nothing on any new element.

### Behaviour tests

Headless Chromium ran 34 checks, all passing, with no page errors. They cover focus tracking, the palette, the Mac modifiers, AltGr-safe server keys, directory memory and auto-collapse, the overlay toggle and Esc, tooltip wiring, target sizes, the read rule and both ends of the thread.

## Still generic (honest read)

- **The directory is Slack's sidebar.** For you, Channels and Direct messages with `#` rows is Slack's sidebar almost exactly. The field-log gutter and paper slips make the message list ours, but the left 224px is still the category default.
- **The palette** is the VS Code / Raycast / Linear command palette. That is the right convention, but nothing in it says Aulora except Ember on the counts.
- **The thread line undersells itself here.** In this layout the linked row ends at the divider and the anchor sits 25px past it, so the drawn thread is a short hook rather than a visible line across the panes. It's the most distinctive idea in the frame and the least visible.
- **The paper fold is small on slips.** At 8×16 it reads only up close; the document page's 16×32 fold carries the idea.
- **Two glyphs are weak at 20px.** The elsewhere stack still reads a little like a "copy" icon. The Meetings clock hands are small, so the colour change does much of the work.
- **The account popover, search field and title bar** are stock desktop chrome. They are deliberately conventional, so not slop, but not identity either.

# 01d → 01e Ember Loam (reference design)

Source: `01d-ember-loam.html`, which is unchanged.
Output: `01e-ember-loam.html`.

This is the final pass before the mockup becomes the reference for the Rust GUI. The visual direction is frozen: there are no new motifs, layout changes or palette changes. The pass fixes spec bugs the Rust implementation would otherwise copy, and closes the last identity gaps the council named. The header has a new normative **Interaction spec** (I-1 … I-13), which the Rust implementation follows as written.

Screenshots are in `shots/`, rendered at 1440×900 in headless Chromium:

| Screenshot | State |
|---|---|
| `01e-ember-loam.png` | Default: pointer resting on Theo's grouped line, with the full thread drawn |
| `01e-switcher.png` | `#switcher`: focus on the checked server, no composer ring |
| `01e-palette.png` | `#palette`: For you (Chat only, sums to 4), then a GitHub group |
| `01e-mac-palette.png` | `?mac#palette`: ⌃⌘2 and ↩ render; there is no tofu |
| `01e-chat-split.png` | `#chat-split`: Theo read, counts at 3 |
| `01e-chat-split-list.png` | `#chat-split-list`: overlay with the same rows as directory-1 |
| `01e-account.png` | `#account`: focus on Online, no composer ring |
| `01e-focus-right.png` | `#focus-right` |
| `01e-compose-menu.png` | `#compose-menu`: shared menu anchored to the + |
| `01e-server-list.png` | `#server-list`: the elsewhere chip hides |

## Change table (01e)

| # | Item | Problem | Action | Result |
|---|---|---|---|---|
| 1 | macOS glyphs | Blocker: ⌃ (U+2303) and ↩ (U+21A9) drew as boxes because Noto Sans Symbols 2 lacks both. | Each glyph was rendered from each candidate face at 4× and checked. Three OFL subsets now load only the glyphs they really contain: Symbols 2 for ⌘⇧⌥, **Noto Sans Symbols** for ⌃ and **Noto Sans Math** for ↩. The font stack lists all three, and the header claim is corrected. | Pass. `01e-mac-palette.png` shows ⌃⌘2 and ↩. `document.fonts.check` passes per face. |
| 2 | Mod+K | Dead in the composer, where focus usually sits. | I-2: Mod+K opens the palette everywhere. The one exception is a Notes or Drive doc with a non-empty selection, where it inserts a link (`[data-doc]` plus the doc's `.sel` selection model or a live DOM selection). I-3: composer links come from Mod+Shift+U or from pasting a URL over a selection. Mod+Shift+K still opens the palette inside a doc. The switcher hint now reads "Jump to any server or conversation Ctrl+K", and the shortcut table has two link rows. | Pass. Seven checks, including ⌘K on `?mac` and the Cocoa Ctrl+K fall-through. |
| 3 | Menus take focus | Menus opened without focus. The composer's `:focus-within` drew a second ring around the + menu. | I-4: one menu-button controller for the switcher, elsewhere chip, account and composer menus. Opening focuses the checked item or the first item. ↑/↓ wrap and Home/End jump. Esc closes and refocuses the **actual opener** (elsewhere or server). Tab closes, hands focus to the opener and lets the browser's Tab continue from there. Focus or a pointer press leaving the menu closes it. Field rings moved from `:focus-within` to `:has(input:focus)`, so a button inside a field can't ring the frame. | Pass. The three menu hash states take focus with no composer ring. Root cause of a load-time miss: `#switcher`, `#account` and `#compose-menu` are also element ids, so the browser's fragment navigation blurred the item after DOMContentLoaded. The menu re-takes focus on `load`. |
| 4 | Palette activation | `data-go` pointed at directory rows, so a collapsed directory left focus on `body`. The three modes behaved the same. The query persisted. `#palette` returned focus to `body`. | I-6: options carry `data-dest`, and tabs and rows carry the same key. **Enter**: an existing tab of the destination in a visible pane (focused pane first, then current, then MRU), else its visible row in the focused pane, else the focused pane's current tab (open in place). **Mod+Enter**: always a new tab after the current one. **Shift+Enter**: the other pane's existing tab or a new one there, and that pane becomes focused. Each reopen clears the query. The return target is the focused element, or the current tab when focus is on `body`. A final guard never leaves focus on an invisible element. | Pass. Seven checks: collapsed-row fallback, Theo's tab, no duplicate on Enter, +1 tab on Mod+Enter, +1 tab in the other pane on Shift+Enter, cleared query, `#palette` Esc. |
| 5 | Tab shortcuts | Indices counted hidden tabs. Ctrl+Tab from content restarted at tab 1. | I-7: `assignTabKeys()` numbers only visible tabs and reruns on every layout or tab change. Alt/⌘+N and Ctrl+Tab *select* tabs (MRU stamped). Ctrl+Tab counts from the focused tab button, or from the selected tab when focus is in content. | Pass. In split, Alt+3 is Field trip (Theo's tab is hidden). Ctrl+Tab from the composer goes to Launch board. |
| 6 | Directory overlay | Tab reached the covered voice-playback button. | I-9: any focus outside the overlay and its toggle closes the overlay. Esc still refocuses the toggle, and the toggle stays topmost. | Pass. A 30-step Tab walk never lands on a covered control while the overlay is open. |
| 7 | Rail click | Only checked `.tab.current`. | I-8: collect every tab of the feature in visible panes. Rank by focused pane, then current, then MRU. Select it and focus its content, or the tab button. Open a new tab only when none exists. Mod-click or middle-click always opens a new tab; Shift-click opens in the other pane. | Pass. Six checks: Board selects the existing tab, Drive crosses panes, Calendar adds once and then reuses, the focused pane wins in Chat\|Chat, Mod-click adds. |
| 8 | Second composer's + | It had no menu, so voice recording was unreachable from Theo's DM. | I-5: one `#compose-menu` at body level, anchored to the + that opened it (left edges aligned, 8px above that composer, clamped to the window). Actions target that composer's conversation, then return focus to its input. | Pass. "Recording a voice message for Theo Park" fires, the menu re-anchors to the left +, and Esc returns to the opener. |
| 9 | Action strip on grouped rows | It covered the last ~90px of the line it acts on. | I-10: head rows keep the flush dock over the name line. On grouped rows (`.cont`) the strip straddles the row's top edge (`top: −14px`, left corners rounded). Rule: it never covers the row it acts on. | Pass. Text-range rects don't intersect the strip; the head row is flush. |
| 10 | Close slot | "Launch bo ×" overlapped on hover. | I-11: every non-current tab reserves the 24px slot plus its 8px inset **at all times** (the VS Code convention), so hover never reflows the strip. The pip or count is centred in the slot and hides under ×. | Pass. The title ends before ×, and the tab width is unchanged on hover. |
| 11 | Stale `.hovered` | It persisted into every state's screenshot. The thread didn't redraw on directory changes. | `.hovered` is cleared for any non-default hash and by the first real `pointermove`, `pointerdown` or `focusin`. Those listeners attach after the first render, so the default frame keeps the stand-in. A ResizeObserver now also watches `.conversation` and `.page`. | Pass. Seven non-default states are clean, pointer and focus each clear it, and the path start follows the tick after a collapse. |
| 12 | Presence cutouts | Mismatched on hover. | `.tab:not(.current):hover` → `surface-1`. Rail and call buttons on hover → `surface-2`. | Pass. Computed ring colours match. |
| 13 | Names and sizes | Search had no accessible name. The combobox name included the hint. Inputs were 20–21px tall. | Explicit `aria-label`s. Every field input is 24px tall. A press on the composer's empty padding focuses its input. `--status-border` is in the proposed tokens. | Pass. Checked with `getByRole` with `exact` names. |
| 14 | For you | Review requests were inside For you, so the palette numbers summed to 6 against 4. | For you is Chat only. Review requests moved to a **GitHub** group with the rail's 2. The header's unread rule is rewritten. | Pass. Palette sum = For you row = Chat rail, as 4/4/4 by default and 3/3/3 in split. |
| 15 | Pip vs number | A collapsed directory left the tab with only a pip. | `updateTabCounts()` runs on every layout or count change: pip when Theo's row is visible in the same pane, the number when it isn't. | Pass. |
| 16 | Thread line | A 25px hook, half under the strip. | I-12: one path runs from the tick down into the row's bottom padding, along it under no text to the message's content edge, then one cubic across the divider to the anchor's left edge. The cubic's span widened from 25 to 49px (+24) by starting at the content edge. The stroke is 2px. The tick stays a ring and thickens from 2 to 3px. New `thread-ink` (#a95f37, 4.05:1 on highlight) rings the anchor, so both ends share a hue. The end dots are gone. | Pass. Geometry, ring, and the thread-ink box-shadow are checked. |
| 17 | Weak glyphs | Meetings "soon" was green clock hands. Board was a 2×2 launcher grid. Elsewhere was a copy-like stack. | Meetings: the plain glyph with "11:00" under it (12px, 600, tabular, `rail-text`). The `f-meetings-soon` symbol is removed. Board: three top-aligned columns, 14/8/11 tall. Elsewhere: a ghost monogram chip, an outlined "NB" with its count beside it (not on top). The account menu's "Show server list" gets its own column icon. | Pass. |
| 18 | directory-2 | Listed 3 channels and 2 DMs. | Lists the same 6 channels and 4 DMs as directory-1, with both + buttons. Only the selection differs. | Pass. The `data-dest` lists are identical. |
| 19 | Slip fold | 8×16 was hard to see. | 12×24 (2:1 kept). The page keeps 16×32. | Pass. |

## BRIEF.md verification (01e)

### Contrast (01e, WCAG 2.2 AA, computed)

The 01d pairs hold. New or changed pairs:

| Pair | Ratio | Requirement |
|---|---|---|
| `thread-ink` on `highlight` (anchor ring while drawn) | 4.05 | 3 |
| `thread-ink` on `paper` | 4.25 | 3 |
| `thread` on `surface-2` / `chat` (2px line, hot row / plain row) | 4.99 / 5.33 | 3 |
| `rail-text` on `rail` ("11:00", 12px text) | 10.54 | 4.5 |
| `control` on `rail` (ghost chip outline) | 5.14 | 3 |
| `text-muted` on `rail` (ghost "NB") | 8.57 | 4.5 |

### Font sizes: 6 (01e)

- 12, 14, 15, 18, 20 and 36, all as tokens.
- 33 `font-size` declarations and 6 `font:` shorthands, each a token or `inherit`.

### Weights (01e)

- `font-weight`: 400 ×3, 500 ×8, 600 ×21, 700 ×2.
- Static faces only, with `font-synthesis: none`.

### 24px targets (01e)

- Every visible button, input, checkbox, option and separator measures at least 24×24 in four states (default, `#chat-split`, `#chat-split-list`, `#server-list`).
- Inputs were added to this check in this pass.

### Browser-only effects (01e)

- There are 0 `backdrop-filter`, `mix-blend`, `blur(`, `font-variation` or viewport-unit hits.
- The one `filter:` match is the `.filter:has(…)` selector.
- `clip-path` appears once, in `.sr-only`.
- The menu anchor and thread path are set by script at runtime. There are 0 `style=` attributes in the source.

### Tokens and spacing (01e)

- No raw hex appears outside `:root`.
- New tokens: `thread-ink`, plus `status-border` now listed.
- Literal px outside `:root` are 1px hairlines, 2px strokes, the 1440×900 overlay, and the tick's 3px thickened stroke. The rest appear only in comments.

### Detector (01e)

- `impeccable detect` reports 16 findings, the same set as 01d: 15 "cramped padding" on fixed-height chrome, and the pinned Space Grotesk.

### Behaviour tests (01e)

- Headless Chromium ran **109 checks: 109 pass, 0 fail, no page errors**, on three consecutive runs.
- Items 2–8, 11, 14 and 15 have dedicated checks, and the 01d regressions are carried over.

## Still open (honest read)

- **Tab content is static.** Selecting a tab moves selection, focus, rail and read state, but the pane keeps its drawn content. The header says so. The Rust app swaps content.
- **"Open in place"** for a destination with no tab and no visible row focuses the current tab and announces the result. That is the right focus target, but the content swap isn't drawn.
- **Reserved close slots** make non-current tabs 20px wider than in 01d. That is intentional (no reflow), but the left strip has less room before tabs fold into All tabs.
- **The directory, palette and account chrome** are still the category convention, as noted in 01d.

# 01e → 01f Ember Loam (interaction spec)

Source: `01e-ember-loam.html`, which is unchanged.
Output: `01f-ember-loam.html`.

This pass fixes the interaction spec only. Layout, palette, type and motifs are frozen. The council (Astra, Opus, DeepSeek) passed 18 of 19 01d→01e items with no visual regressions, then raised nine groups of findings, A–I. All nine are resolved in the header's normative spec. The spec is now I-1 … I-15, with a Terms block and one shortcut table. Each group is also shown in the mockup and covered by checks.

Two structural changes were needed to make the rules testable:
- **Each pane now has a real scroll viewport.** The message log is `.log` and the document's page viewport is `.doc-scroll`. In 01e nothing scrolled, so "scrolled out" and "flip" could not be tested. The default frame is pixel-identical apart from the lifted grouped-row strip.
- **Tab folding into All tabs is real.** It was only described in 01e.

Screenshots are in `shots/`, rendered at 1440×900 in headless Chromium. Every 01e state is kept, as is `?mac`.

| Screenshot | State |
|---|---|
| `01f-ember-loam.png` | Default: the grouped-row strip is now lifted to sit on top of the first line |
| `01f-switcher.png`, `01f-account.png`, `01f-compose-menu.png` | Menu states. `#compose-menu` now focuses the first item (G) |
| `01f-palette.png`, `01f-mac-palette.png` | Jump palette |
| `01f-new-tab.png` | **New** `#new-tab`: the new-tab palette, named "Open in new tab", with no Servers group, the footer "Enter Open in new tab", and the "Open in left pane" hint hidden |
| `01f-chat-split.png`, `01f-chat-split-list.png` | Theo's DM rows now have action strips (B) |
| `01f-focus-right.png`, `01f-server-list.png` | As in 01e |
| `01f-single-pane.png` | **New** `#single-pane`: one live pane |
| `01f-doc-left.png` | **New** `#doc-left`: the document pane on the left with its anchor in the right margin. The thread line leaves through the gutter and passes under the docked directory |
| `01f-empty-pane.png` | Single pane after closing every tab: the empty state, focused |
| `01f-fixture-all-tabs.png` | Fixture (narrow left pane): two tabs folded, the All tabs menu open |
| `01f-fixture-long-grouped.png` | Fixture (full-width first lines): the lifted strip on a grouped row |
| `01f-fixture-long-name.png` | Fixture (64-character name): the name is ellipsized before the docked strip |

## Change table (01f)

| # | Item | Council finding | Action | Result |
|---|---|---|---|---|
| A | Palette is modal | **Blocker.** Alt+3 switched to Theo's tab behind the dialog and marked it read. Ctrl+Tab changed the background tab. | I-6 and I-15 step 3: while the palette is open it owns dispatch, and only an allow-list runs. The allow-list is ↑/↓, the three Enters, Esc, Tab/Shift+Tab (contained), the field's own text editing, and Mod+K/Mod+Shift+K/Mod+T (select the query). It also has two intentional transitions: Mod+Shift+F (search) and the call controls Mod+Shift+M/D. Every other app shortcut is consumed. A pointer press on non-interactive content (headings, footer, hint) keeps focus in the field. The scrim closes on `click`, so the press never reaches what's behind it. Every `focusin` outside the dialog returns to the field. Read rule: a conversation under the palette is never read, and the check runs again on close. | **Pass.** 25 checks. Each of 11 shortcuts is tried while the palette is open (Alt+3, Alt+9, Ctrl+Tab, Ctrl+PgDn, Ctrl+1, Ctrl+Shift+2, Ctrl+W, F6, Alt+←, Ctrl+\\, Ctrl+Shift+L): none changes a tab, a pane or the read state. Selecting Theo's tab programmatically behind the palette leaves Chat at 4; Esc then reads it (3). Clicking the scrim over a tab doesn't select that tab. |
| B | Strip never covers its row | **Blocker.** The 01e check passed only because the sample line was short. Theo's DM had no strips. | I-10 is reworded to say what actually holds. **Head row:** the strip docks in the corner, and the name line reserves `strip width − row end padding + 8px` (68px). Long names ellipsize; the full name stays in the accessible name. **Grouped row:** the strip is lifted so its bottom edge meets the top of the first line box (`top: 4px − 28px`). It may cover the trailing end of the row above. **Flip:** if the lifted strip would leave the log's viewport, it moves below the last line. Keyboard focus scrolls with `scroll-margin-block: 28px`. All three Theo DM rows have strips (React, Reply or Edit, More) that follow the row in Tab order. | **Pass.** 16 checks. Each check hovers every row and intersects the strip with every text rect of that row, clipped to an ellipsized box. It runs over the default left pane, the `#chat-split` right pane, long lines + long names in both split panes, a narrow 476px pane, and the chat pane in the right-hand slot. The flip is tested with a scrolled tall log. Tab from Theo's 10:30 row reaches React → Reply → More. |
| C | In place vs new tab | Enter could navigate in place across features. In-place had no defined effects. Mod+T had no mode. Reuse ignored folded tabs. | I-6: reuse searches **every logical tab** (folded included), ranked focused pane, then current, then MRU, and reveals the winner. Then Enter navigates in place **only if the current tab has the destination's feature**; otherwise it opens a new tab after the current one. In place keeps the tab id and changes the destination, title, icon and name. It pushes history, moves the directory row's `aria-current` and re-asserts the rail's. Focus goes to the composer for Chat, the editor for documents, and so on for each feature. **New-tab palette** (Mod+T, a strip's +): Enter always creates a new tab in the origin pane, Servers are hidden, and the footer says so. I-8 rail clicks use the same logical-tab search. Back and forward work per tab. | **Pass.** 24 checks. In place keeps the tab id; the heading, composer name, row selection and Back all follow. Back and Forward round-trip. Enter on a Chat destination from Drive adds a tab after Q3. A folded Field trip is reused and revealed by the palette, by the rail and by All tabs. The right +'s palette adds in the right pane and Esc returns to that +. |
| D | Single pane, closing, pane focus | No rule. | **I-14** (new). Shift+Enter, Shift-click (rail, option, directory row) and Mod+\\ open a split to the right when there is one pane. Shift-click reuses the other pane's tab like Shift+Enter. Close selects the MRU tab, else the left neighbour, else the right. Focus goes to content after Mod+W from content, and to the new current tab button after a close from the strip. A pane's last tab closing unsplits; the other pane takes the width and restores its last focus. With one pane, the last close shows an empty state ("Nothing is open in this pane" and Open…, which starts the new-tab palette) and never closes the window. Each pane remembers its last focused element. | **Pass.** 22 checks: split-right from `#single-pane` by Shift+Enter, Shift-click on the rail and Shift-click on an option; reuse on Shift-click; MRU; the left neighbour with no MRU; unsplit with the composer restored; the empty state focused, with no rail `aria-current`; the empty state's button refilling the pane; F6 restoring a checklist item rather than the page; mac ⌘⌥←/→ without wrapping. |
| E | Shortcuts per platform | I-2 and I-7 disagreed ("Mod+1…9 (Alt…)"). Tab 9 wasn't the last tab. No Ctrl+PgUp/PgDn. F6 on macOS. Ctrl+Shift+U on Linux. The palette hint inside a doc. IME. | **I-15** (new) defines dispatch order: IME first, then AltGr, then palette, then an exact-set table, then the field. Letters match the produced Latin letter, falling back to the physical key; digits and punctuation match the physical key. The **tab modifier** is named on its own: Alt on Windows/Linux, ⌘ on macOS. 1…8 count visible tabs and 9 selects the last logical tab. Windows/Linux add Ctrl+PgDn/PgUp; macOS adds ⇧⌘] / ⇧⌘[. **Pane:** F6/Shift+F6 on Windows/Linux, and ⌘⌥←/→ on macOS. F-keys are system keys on macOS and ⌃F6 is the system's "Move focus to the floating window"; ⌘⌥arrows are the established split-pane keys (iTerm2) and have no Cocoa text binding. **Link:** Mod+Shift+L in every rich-text surface, with Mod+K as the doc-selection alias. A "never bound" list per OS covers Ctrl+Shift+U, Ctrl+. and Ctrl+; (IBus and Fcitx), AltGr, and the macOS system keys. Palette hints show Mod+Shift+K while focus is in a document. | **Pass.** 27 checks, including: Ctrl+Shift+U unbound; Ctrl+Shift+L in the composer and doc but not in search; synthetic `isComposing` and `keyCode 229` events; a Cyrillic `л` on the K key; ⌥⌘1 typing `¡`; Ctrl+Win+K and Ctrl+Alt+T not matching; Alt+9 on a folded last tab; Alt+2 counting only visible tabs; Ctrl+PgUp wrapping; mac ⇧⌘[ ] and ⌘9; the hint switching to Ctrl+Shift+K and ⇧⌘K; the header table carrying every key. |
| F | Mod+K selection owner | Ctrl+K on the toolbar's Insert-link button opened the palette. | I-2: the owner is the focused pane's document view. Focus inside the view **or on its own toolbar** counts. The selection is the view's model, never the window's, so a selection in the other pane's document doesn't capture Mod+K in the composer. | **Pass.** 5 checks: the toolbar with a selection inserts a link (also ⌘K on `?mac`); the composer with a doc selection in the other pane opens the palette; the toolbar without a selection opens the palette; the toolbar button advertises both keys. |
| G | Menus | The spec said "pointer leaving closes it". There was no ↓/↑ open and no type-ahead. Return targets inside menus were lost. `#compose-menu` focused item 3. | I-4 is restructured into Open, Inside, Return, Dismiss and Targets. Exactly three things dismiss a menu: a pointer press outside both the menu and its opener, focus outside both, and window blur (which returns focus to the opener). Pointer movement never does. ↓ opens on the first item and ↑ on the last. Type-ahead builds a 500ms prefix and cycles on a repeated letter. A return target inside a closed menu resolves to that menu's opener. `#compose-menu` focuses the first item. | **Pass.** 12 checks, including ↓ on Account landing on "Set a status message" (not the checked item), and the sequence s → Speaker, s → Show server list, "si" → Sign out, d → Do not disturb with wrapping. Pointer sweeps keep the menu open. Blur closes it and focuses the opener. The switcher footer → palette → Esc lands on the server button. |
| H | Thread-line geometry | The line was one-sided, unclipped, and drawn when an end was off-screen. | I-12: the line is side-aware. With the anchor on the left it runs from the tick through the empty gutter to the row's start edge, then a cubic to the anchor's right edge. Anchors sit in the page margin nearest the divider, so `#doc-left` puts them in the right margin. The path is clipped to the union of the two **content viewports** (log and page viewport), so it passes under the tab strip, headers, toolbar, composer, docked directory and pane border. It is drawn only while both ends are inside their viewports **and uncovered** (the overlay, a menu or the scrim hides it). It recomputes on scroll in either pane and on every layout change. | **Pass.** 13 checks: the clip equals both viewports; `#doc-left` geometry, with the anchor in the right margin and the directory outside the clip; the path following the tick on log scroll and the anchor on page scroll; the line hidden when the tick or the anchor scrolls out, and when the directory overlay covers the tick; the line returning when scrolled back. |
| I | Directory ownership | The per-pane localStorage key mixed preference and width. | I-9: the **preference** is per tab id and persisted, and only the docked toggle writes it. A new Chat tab copies its source tab's preference. The **constraint** (520px) is per pane and temporary, and it wins: the toggle then opens an overlay that never writes the preference. Widening restores the stored preference unchanged, and switching tabs applies that tab's preference. | **Pass.** 10 checks: no write in narrow or overlay mode; narrow → wide restores both open and closed; the preference is per tab (Theo's tab open, design-review closed, in the same pane); it is read back on load; a new tab copies it. |

### Final I-rule list

I-1 Focus ownership · I-2 Mod+K and selection ownership · I-3 Links · I-4 Menus · I-5 One composer menu · I-6 Palette · I-7 Tab keys · I-8 Rail click · I-9 Directory (Chat tabs) · I-10 Message actions · I-11 Tabs · I-12 Thread line · I-13 Composer hit area · I-14 Panes: single-pane mode, closing, pane focus · I-15 Keyboard dispatch (plus the normative shortcut table).

## BRIEF.md verification (01f)

### Contrast (01f, WCAG 2.2 AA, computed)

The 01e pairs hold. These pairs are new:

| Pair | Ratio | Requirement |
|---|---|---|
| `text-muted` on `chat` (empty-state line) | 7.37 | 4.5 |
| `text` on `surface-3` (empty-state button, All tabs hover) | 11.31 | 4.5 |
| `text-muted` on `surface-3` (empty-state kbd, strip icons) | 5.73 | 4.5 |
| `text` on `surface-2` (All tabs items) | 13.63 | 4.5 |
| `control` on `chat` (thin scrollbar thumb) | 4.42 | 3 |

### Font sizes: 6 (01f)

- The six are 12, 14, 15, 18, 20 and 36.
- There are 34 `font-size` declarations and 6 `font:` shorthands, each a token or `inherit`.
- Every text node's rendered size and weight were also checked in 11 states, including the empty pane.

### Weights (01f)

- `font-weight`: 400 ×4, 500 ×8, 600 ×22, 700 ×2.
- Static faces only.

### 24px targets (01f)

- 0 visible targets are under 24×24 in 12 states: default, `#chat-split`, `#chat-split-list`, `#server-list`, `#single-pane`, `#doc-left`, `#new-tab`, `#palette`, `#account`, `#switcher`, All tabs open, and the empty pane.

### Browser-only effects (01f)

- There are 0 `backdrop-filter`, blend-mode, `filter:`, `blur(` or `font-variation` hits.
- Scroll viewports use `scrollbar-width: thin` with token colours: a plain native scrollbar.
- The thread clip is two rectangles.
- There are 0 `style=` attributes in the source. Positions and clip rects are set by script at runtime.

### Tokens (01f)

- No raw hex appears outside `:root`, in either the CSS or the script.
- There are no new tokens.

### Detector (01f)

- `impeccable detect` reports 16 findings, identical to the 01e set (diffed): "cramped padding" on fixed-height chrome, and the pinned display face. Nothing is new.

### Behaviour tests (01f)

- Headless Chromium ran **293 checks: 293 pass, 0 fail, no page errors**, on three consecutive runs. The 01e suite had 109.
- The 01e suite is carried over. It was updated where 01f changes a rule: Ctrl+Shift+U → Ctrl+Shift+L, in-place Enter, the `Alt+3 Alt+9` key labels, and per-tab storage keys.
- The adversarial fixtures are:
  - full-width first lines on every row
  - 64-character names
  - narrow panes (476px and 616px)
  - single-pane mode, and the empty pane
  - the document pane on the left
  - tall log and tall page, scrolled so each end leaves its viewport
  - restored tabs with no MRU history
  - synthetic IME, non-Latin and Option-layer key events
- The script is `/tmp/aulora01f/test.mjs`, run as `node test.mjs <abs path to 01f>`.

## Still open in 01f (honest read)

- **Tab content is still static.** In-place navigation now renames the drawn heading, the composer and the row selection, but the messages don't change. Closing the drawn tab leaves its content drawn under the next tab. The header says so.
- **"Until the content is ready, focus waits on the tab button"** (I-6) can't be shown, because content loads instantly here.
- **`#doc-left` with a docked directory** shows only short stubs of the thread line, because the line passes under 224px of directory. That is the rule working as specified, but reviewers may prefer to auto-hide the line, or to route it differently, when chrome covers most of its span.
- **Platform claims are checked by reasoning and synthetic events, not on real hardware.** The checks cover IME (`isComposing` and 229), window blur and the macOS key paths.
  - The Linux "never bound" list covers IBus and Fcitx defaults.
  - Other input methods can grab keys while active. For example, some Chinese IMEs on Windows use Ctrl+Shift+F, which collides with Search. I-15 step 1 only covers active composition, not OS-level grabs.
  - ⇧⌘L relies on app key equivalents beating the default "Search With Google" service.
- **Two new decisions for the council:**
  - Mod+\\ with two panes now means "open the current destination in the other pane", not "split again".
  - Mute/deafen stay live while the palette is open, as call-safety keys.
- **Narrow-window rule 3** (merging both strips below 2 × 520px) is unchanged and untested; the window is fixed at 1440.


# 01f → 01g Ember Loam (last interaction-spec pass)

Source: `01f-ember-loam.html`, which is unchanged.
Output: `01g-ember-loam.html`. After one council check, the product owner freezes this version as the reference design for the Rust GUI.

This pass changes the interaction spec only. Layout, palette, type and motifs are frozen. Every 01f hash state is kept, as is `?mac`, and 01g adds none. Rendered at 1440×900, the 01g frames match 01f pixel for pixel in `#chat-split`, `#single-pane`, `#palette` and `#chat-split-list`. The default frame, `#focus-right` and `#server-list` differ only in the animated speaking waveform (16×8px, its animation phase).

Two additions are drawn in the existing language without new tokens:
- **A find bar.** It uses the filter field, 28px icon buttons and a `surface-1` band.
- **A Mute/Deafen toast.** It uses the popover's surface, border and shadow, and sits next to the call group.

The pane loading state reuses the empty-state block.

The council settled four decisions, (a)–(d), and Astra, Opus and DeepSeek raised eight findings. All are written into the header's normative spec, built in the mockup, and covered by checks. One new rule was needed: **I-16 Find**. Anything the spec can state but a mockup can't demonstrate is in the header's new **Open items for Rust tests** list.

The check script is now in the repo at `tests/01g.test.mjs`, with a one-line `tests/README.md`. The Rust team can reuse it as an acceptance oracle. It needs no `/tmp` paths. It takes `PLAYWRIGHT_CORE`, `CHROME_PATH` and an optional `SHOT_DIR`, and it exits non-zero on any failure.

| Screenshot | State |
|---|---|
| `01g-ember-loam.png`, `01g-switcher.png`, `01g-account.png`, `01g-compose-menu.png`, `01g-palette.png`, `01g-mac-palette.png`, `01g-new-tab.png`, `01g-chat-split.png`, `01g-chat-split-list.png`, `01g-focus-right.png`, `01g-server-list.png`, `01g-single-pane.png`, `01g-empty-pane.png` | Every 01f state, unchanged in look |
| `01g-doc-left.png` | `#doc-left`, hovered. The docked directory sits between the viewports, so there is **no connector**. The tick shows its 3px ring and the anchor its thread-ink ring (c) |
| `01g-fixture-doc-left-connected.png` | The same state with the directory collapsed: the viewports are adjacent and the connector draws |
| `01g-split-from-single.png` | `#single-pane` → Shift+Enter on Nina. A new **chat** pane draws Nina's DM; the Drive pane isn't touched (5) |
| `01g-fixture-loading.png` | `#single-pane` → Shift+Enter on Launch board. The new pane shows "Opening Launch board…" and focus waits on its tab button |
| `01g-find.png`, `01g-find-doc.png` | Find in the conversation ("maps", 1 of 2) and in the document (7) |
| `01g-toast-over-palette.png` | Mod+Shift+M with the palette open. The toast is drawn above the scrim (b) |
| `01g-palette-commands.png` | The palette's Commands group, listed once the query matches ("link") (d) |
| `01g-qwertz-split-tip.png` | `?layout=de`: the split button's tooltip reads "Show in the other pane, Ctrl+#" (d) |
| `01g-divider-min.png`, `01g-divider-drag.png` | The divider after Home (left pane at its 400px minimum, directory collapsed by I-9), and mid-drag (6) |
| `01g-fixture-strip-below.png` | Mira's head row with its name line scrolled out: the strip sits below the last line (4) |
| `01g-fixture-strip-stick.png` | A row that fits neither above nor below: the strip sticks to the viewport's top-right, the one allowed overlap (4). The fixture shortens the log to force this case |
| `01g-fixture-lane.png` | A message taller than the viewport: its text keeps a lane clear, and the strip follows the viewport's top edge inside it (4) |
| `01g-fixture-separator-head.png` | The New line moved above Theo's grouped line, which now renders as a head row (4) |
| `01g-fixture-all-tabs.png`, `01g-fixture-long-grouped.png`, `01g-fixture-long-name.png` | 01f fixtures, re-rendered |

## Council decisions

| # | Decision | Spec | Mockup | Result |
|---|---|---|---|---|
| (a) | **Mod+\\ = "Show in the other pane"** | I-14 Show. The focused pane's current destination opens in the other pane, reusing a matching logical tab there or adding one. Focus moves to that pane. With one pane it splits right first. On an empty pane it does nothing. It never moves a tab. The table row is renamed. | `showInOtherPane()`. Every strip's split button is now this command: it is named "Show in the other pane", carries `aria-keyshortcuts` and a tooltip, works for its own pane, and is disabled while its pane is empty. | **Pass.** 6 checks (a) plus 3 in (5): a new tab with focus following; a second press reuses it; right → left; the right strip's button; labels on all three buttons; split-right from single pane drawing design-review; and Mod+\\, F6 and Mod+W doing nothing on an empty pane. |
| (b) | **Mute and Deafen are global call-safety keys** | I-15 step 3, before the palette. During a call they work everywhere, IME composition still wins, and they change no view, move no focus and mark nothing read. Each press shows a top-layer toast and makes a live announcement. Outside a call they are unbound. | `callKey()` runs before the palette and menus. The `#toast` (z 8) sits above the scrim (z 7). "Leave call" now ends the call state. | **Pass.** 9 checks: inside an open menu (it stays open, focus kept); in the palette (open, focus in the field, toast hit-tested above the scrim, Chat still 4); in the directory overlay; in an empty pane; IME composing wins; after Leave call nothing toggles, toasts or announces. |
| (c) | **The connector only joins adjacent viewports** | I-12 Connector. The connector is drawn only when the facing edges of the two content viewports are separated by nothing but pane borders and the divider. Otherwise only the endpoint emphasis shows (the 3px tick and the thread-ink anchor ring). Recomputed on directory changes, divider moves and resize. | `viewportsAdjacent()`. The covered-end test now looks through the divider's hit area, which draws nothing at rest (in `#doc-left` with the directory collapsed, it sat over the tick). | **Pass.** 7 checks: `#doc-left` docked (no connector, both ends emphasized) → collapsed (draws, geometry exact) → reopened (hidden again); a resize that narrows the chat pane collapses the directory and the connector draws; the default split is adjacent. |
| (d) | **Keep ⇧⌘L and Ctrl+Shift+F, make everything rebindable and reachable** | I-15 Registry, Labels and Editor-local keys; I-3 macOS; "Known OS grabs". There is one command registry for labels and dispatch, rebinding through Settings ▸ Keyboard shortcuts, and conflicts refused by name. Search and Insert link are also reachable by click and from the palette. Microsoft Pinyin's Ctrl+Shift+F and the ⇧⌘L Services key are recorded. Insert Link is Edit ▸ Insert Link, handled in `performKeyEquivalent:`. Ctrl+E is a Windows-only search alias. Punctuation labels follow the layout. | A `REGISTRY` feeds `renderKeys()` and `hit()`. `rebind()` stands in for Settings. `?win`/`?linux` select the platform and `?layout=de|fr` the labels (or the Keyboard Map API when present). A palette Commands group holds Search messages and Insert link. The toolbar link button works by click. | **Pass.** 18 checks: a rebind moves the field label, the kbd and the palette hint, and dispatch follows it (the old key dead, the new one live); a conflict is refused and named; Ctrl+E on Windows only; `de` → Ctrl+#, `fr` → Ctrl+\* with physical-key dispatch; mac + `de` → ⌘#; the Commands group is hidden by default, found by query, and Enter works for both commands; toolbar click; Commands never appear in New tab mode. |

## Findings

| # | Finding | Action | Result |
|---|---|---|---|
| 1 | **Drafts belong to the conversation** (blocker from Astra; Opus agreed) | I-6 Drafts: keyed by server + conversation (a document's pending comment by server + document view). Duplicate tabs share one draft, as they share read state. Selection, scroll, history and the directory preference stay per tab. In-place navigation saves the outgoing draft, then restores the destination's, then sets Send. Document views share one model with separate selections. | **Pass.** 7 checks: a draft enables Send; in-place to #engineering shows an empty composer with Send disabled; Back restores the draft with Send enabled; a directory click restores #engineering's own draft; a second Theo tab shows the same draft, and typing in either composer updates the other; history stays per tab. Two document views can't be drawn here: **open item 10**. |
| 2 | **Exact modifier sets in the palette and menus** | I-6 Exact sets and I-4 Exact. The IME and AltGraph checks run first. ↑/↓ and Esc act with no modifier. Enter acts in exactly four sets: Enter, Mod+Enter, Shift+Enter and **Mod+Shift+Enter, now specified as a new tab in the other pane, never reused**. A press on an option uses the same sets, so Ctrl-click and ⌘-click open a new tab. Alt, Ctrl+Alt, ⌃↩ and ⌃-click on macOS do nothing. | **Pass.** 20 checks: Alt+Enter, Ctrl+Alt+Enter, Alt+↓, Ctrl+↓, Shift+Esc and Ctrl+Esc all leave the palette as it was; Mod+Shift+Enter opens a new tab in the other pane and never reuses; Ctrl-click opens a new tab and Alt-click does nothing; on mac ⌃↩ and ⌃-click do nothing and ⌘-click opens a new tab; in menus Alt+↓, Ctrl+↓, Ctrl+End, Ctrl+Enter and Shift+Esc do nothing, while plain ↓ still moves. |
| 3 | **Palette dismissal** | I-6 Pointer: the scrim closes only when both the press and the release land on it. The browser sends a press on the scrim released over the dialog to the scrim too (their common ancestor), so both ends are tracked. | **Pass.** 3 checks: a drag from the field onto the scrim stays open; a press on the scrim released over an option stays open; a press and release both on the scrim closes it. |
| 4 | **I-10 geometry** | I-10 is now an ordered placement list: **Lane** (a message taller than the viewport minus one strip: the text keeps clear and the strip follows the viewport top inside the lane), the head row docked or grouped row lifted when they lie entirely inside the viewport, **Below**, and **Stick** (the viewport's top-right corner, the one allowed overlap). A separator always ends a group. | **Pass.** 8 checks: a head row with its name line out of view flips below and clears its text; stick at the top-right corner; the lane is set by layout before any hover, with the strip at the viewport top and clear of the text; a separator turns the grouped line into a head row whose strip docks clear. |
| 5 | **I-14 pane lifecycle** | Closing a pane's last tab clears every split-only state and recomputes folding, logical tabs, tab keys and All tabs. Pane visibility no longer comes from `body.split`. **A split opens a new pane that draws its destination** (chat or document) or shows the loading state, and the panes it reuses keep their tabs. An empty origin pane is reused. Mod+W acts on the focused tab button's tab. Mod+W, Mod+\\ and F6 do nothing on an empty single pane. **macOS ⌘W there is File ▸ Close Window**, chosen because a dead ⌘W reads as broken on macOS, it takes a second press after the last tab, and it quits nothing. Jump Enter that reuses a tab in the other pane moves focus there. Mod+T in Jump switches to New tab (Mod+K switches back). | **Pass.** 16 checks: closing all of `#chat-split`'s right tabs leaves no split, All tabs equals the strip, and Alt+9 picks the last tab; Shift+Enter on Nina from a single pane opens a chat pane named for Nina, with Drive's tabs kept; Launch board opens in the loading state with focus on its tab, and the reused pane's tabs come back; an empty origin pane is reused; Mod+W on a focused non-current tab, twice; the empty-pane no-ops; mac Close Window; Jump Enter focus; Mod+T ↔ Mod+K with the query kept. |
| 6 | **Split button and divider** | I-14 Show (the button) and I-14 Resize. The divider is a focusable splitter whose value is the left pane's share. Each pane has a 400px minimum (30–70). ← and → move 16px; Home and End go to either minimum; a pointer drag follows the pointer. A new split opens at 59 : 41. The ratio is stored per window and server, restored, and re-clamped. Every move recomputes the 520px constraint, folding and the connector. The divider belongs to neither pane. | **Pass.** 13 checks: the left button = Mod+\\; focusing the divider keeps pane focus; value, min and max; ← and → by 16px; Shift+← ignored; Home and End to 400px; the directory collapses under the constraint without writing the preference; the stored ratio restored on load; the drag state; a 100px drag; clamping; → in `#doc-left` grows the left pane. |
| 7 | **Find** | **I-16 Find** (new) covers scope, field, matches, movement and closing. Find matches use flat `surface-3` on chrome and `shade` on paper, plus a 2px underline on the current match. The I-15 Editor-local keys paragraph and a table line cover Mod+B/I/U, undo and redo, and zoom: they belong to the focused rich-text surface, not the app table. | **Pass.** 19 checks: Mod+F opens the bar above the log, focused and named; "maps" gives 1 of 2; Enter and Shift+Enter, F3 and Shift+F3, and the bar's buttons all wrap; Alt+Enter is ignored; Mod+F again selects the query; No matches; Esc clears and returns to the composer; the document's find; Ctrl+K from the find field opens the palette; Esc returns to the page; Mod+F is consumed while the palette is open; mac ⌘G and ⇧⌘G; Mod+F does nothing in an empty pane. |
| 8 | **Wording** | I-4: "Close" is separate from "Dismiss" (three external events), and Space is part of a live type-ahead prefix. I-9: opening the overlay focuses its filter. I-6: server switch covers panes, tabs, focus, drafts and the call. I-12: "entirely inside". I-15/I-14: ⌘⌥←/→ is recorded as a deliberate difference from browsers. | **Pass.** 22 checks: 21 header assertions (each wording fix, each council decision, the renamed row, and I-1…I-16 in order) plus the type-ahead behaviour ("set a" → Set a status message, with the menu still open). |

### Final I-rule list (01g)

I-1 Focus ownership · I-2 Mod+K and selection ownership · I-3 Links · I-4 Menus · I-5 One composer menu · I-6 Palette · I-7 Tab keys · I-8 Rail click · I-9 Directory (Chat tabs) · I-10 Message actions · I-11 Tabs · I-12 Thread line · I-13 Composer hit area · I-14 Panes: split, show, resize, closing, pane focus · I-15 Keyboard dispatch · I-16 Find (plus the normative shortcut table, Never bound and Known OS grabs).

### Open items for Rust tests (mirrored from the header)

1. Real Mac: ⇧⌘L reaches Edit ▸ Insert Link through `performKeyEquivalent:` with the "Search With Google" service on ⇧⌘L.
2. Real Mac: ⌘W on an empty window closes it, and the File menu reads Close Window there and Close Tab otherwise. Aulora keeps running, a call continues, and reopening restores the layout.
3. Real Windows with Microsoft Pinyin: Ctrl+Shift+F is grabbed; the search field, the palette's Search command and Ctrl+E all still open Search.
4. Real hardware on every platform: every default binding reaches its command, and every "Never bound" key reaches the OS or IME.
5. Non-US layouts (QWERTZ, AZERTY, Cyrillic, Option layers): layout labels, physical-key dispatch, relabelling on a live layout change.
6. Real IME preedit (Japanese, Chinese, Korean) in a composer, the palette and the find field, including the call keys.
7. The Settings ▸ Keyboard shortcuts UI: conflicts, persistence, and menus, tooltips and accessible names following a rebind.
8. Content swap and the loading state, with focus waiting on the tab button.
9. Draft persistence across tabs, duplicates, server switches and restart; Send never enabled early.
10. Two views of one document: one model, separate selections and carets, Mod+K ownership per view.
11. Server switch restores each server's layout, ratio, focus memory and history.
12. Divider persistence and clamping on real resize; narrow-window rule 3.
13. Thread-connector adjacency and clipping in the GPU path renderer under real resize and font fallback.
14. Find over unloaded history, and performance on long conversations and documents.
15. Screen readers (NVDA, Narrator, VoiceOver, Orca via AccessKit) speak the call toasts, the find count, the divider value, and pane and tab names.
16. Real OS focus loss for menus and the read check; a real drag from the palette field onto the scrim.

## BRIEF.md verification (01g)

### Contrast (01g, WCAG 2.2 AA, computed)

The 01e and 01f pairs hold. These pairs are new:

| Pair | Ratio | Requirement |
|---|---|---|
| `text` on `surface-3` (find match, toast text, current-match underline) | 11.31 | 4.5 (3 for the underline) |
| `ink` on `shade` (find match on paper, its underline) | 11.91 | 4.5 (3 for the underline) |
| `text-muted` on `surface-1` (find count) | 7.73 | 4.5 |
| `text-muted` on `bg` (find field placeholder) | 8.34 | 4.5 |
| `control` on `chat` (toast border) | 4.42 | 3 |
| `text-muted` on `chat` (loading line) | 7.37 | 4.5 |
| `text-muted` on `surface-3` (split tooltip kbd) | 5.73 | 4.5 |

### Font sizes: 6 (01g)

- The six are still 12, 14, 15, 18, 20 and 36.
- There are 35 `font-size` declarations (27 `--tiny`, 3 `--copy`, and one each of `--title`, `--sub` and `--ui`, plus 2 `inherit`) and 6 `font:` shorthands, all tokens.
- Every text node's rendered size and weight are checked in 13 states, now including the find bar and the toast.

### Weights (01g)

- `font-weight`: 400 ×4, 500 ×8, 600 ×23, 700 ×2.
- The one added weight is the toast's 600.
- Static faces only.

### 24px targets (01g)

- 0 visible targets are under 24×24 in 14 states: the 12 states from 01f, plus the open find bar and the palette's Commands group.
- The split button lost its 28px size once it gained a tooltip child. It is now sized explicitly.

### Browser-only effects (01g)

- There are 0 `backdrop-filter`, blend-mode, `filter:`, `blur(` or `font-variation` hits.
- The only new transform is a 180° rotation of the "previous match" chevron.
- There are 0 `style=` attributes in the source. Strip offsets, `--side-width` and clip rects are set by script at runtime.

### Tokens (01g)

- No raw hex appears outside `:root`, in either the CSS or the script.
- There are no new tokens.

### Detector (01g)

- `impeccable detect` reports 16 findings, identical to 01f (diffed): nothing new.

### Behaviour tests (01g)

- Headless Chromium ran **453 checks: 453 pass, 0 fail, no page errors**, on three consecutive runs. The 01f suite had 293.
- The script is `tests/01g.test.mjs`.
- The 01f suite is carried over. Three checks changed with the rules:
  - Shift-click from a single pane now opens a chat pane for Nina.
  - `#chat-split` detaches Theo's left tab rather than hiding it.
  - The `#doc-left` connector checks moved into (c), because the docked directory now hides the connector.
- The palette-modality loop also covers Ctrl+F and F3.

## Still open in 01g (honest read)

- **Pane content is still one drawing per pane.** A new pane draws a conversation or a document. Board, GitHub, Calendar and Meetings show the loading state, because nothing in the mockup draws them. That is honest, but a reviewer clicking around will see "Opening Launch board…" stay up. For the same reason the mockup keeps one find query per pane, where the spec keeps one per tab.
- **Stick is reachable but narrow.** With the lane threshold at "viewport minus one strip", Stick only happens when a row is within 28px of the viewport's height and crosses its top edge. The fixture has to shorten the log to show it. It is still the one allowed overlap, stated and tested.
- **The toast and the hidden call state are mockup-level.** There is no real audio, and "Leave call" can't be undone without reloading (a hash change restores it).
- **The divider ratio is stored once per window here.** The spec says per window and server, because server switching isn't drawn (open item 11).
- **`rebind()` stands in for Settings ▸ Keyboard shortcuts.** The settings UI itself isn't drawn (open item 7).
- **Everything platform-specific is checked with synthetic events and forced platforms** (`?mac`, `?win`, `?linux`, `?layout`), not on real hardware. Open items 1–6 are where that is settled.

# 01g final fixes (freeze)

Input: the final council check (Astra, Opus, DeepSeek) on `01g-ember-loam.html`. Output: the same file, edited in place and marked **FROZEN reference design · 16 December 2026 · changes need owner approval** on the header's first line. Changes from now on need the owner's approval.

This pass is text-only on the Interaction spec (I-1 to I-16) and the open items. The only behaviour changes are the ones the new wording requires, and each is small. Visuals and screenshots are unchanged: the default, `#account`, `#palette`, `#chat-split` and `#single-pane` re-rendered at 1440×900 differ from the stored shots only by anti-aliasing noise in glyph edges and the animated waveform, and they look identical at 4×. No shot was re-rendered.

## Blockers resolved

| # | Finding | Resolution (where) |
|---|---|---|
| 1 | Shortcut collisions on non-US layouts (AZERTY Ctrl+− on Digit6; Ctrl+, producing `;` on Linux) | New **I-15 Layout resolution**. Every binding (app and editor-local, default or rebound) is resolved against the active layout before it is registered. Never-bound and reserved chords are compared by what the layout produces, and they take precedence. Collision precedence is: letters, then physical keys, then character-matched editor keys. A losing or reserved default is dropped for that layout, with no shortcut in its label, and the command stays reachable by pointer and palette. Rebinding refuses reserved chords, bindings with no modifier, Shift alone on text keys, and conflicts, editor-local ones included. Resolution runs again on a live layout change. The Never-bound list now says it compares produced chords. **Mockup:** `resolveKeys()` drops reserved chords per layout (`?linux&layout=fr` shows Settings without a shortcut), and `rebind()` makes the new refusals. |
| 2 | Zoom matching (US `+` needs Shift) | I-15 Editor-local keys. Zoom in is Mod+= / Mod++ by produced character, plus numpad +, and the Shift the layout needs is ignored. Zoom out is Mod+− on the physical Minus key, plus numpad −. Reset is Mod+0 on Digit0, plus numpad 0. Editor-local commands are registry commands: they match only in a focused rich-text surface, they can be rebound, and they take part in every conflict check. Tab, rail and server digits are top-row only. **Mockup:** `match()` follows these rules. |
| 3 | Narrow windows vs 400px panes | I-14 Resize: the pane minimum is min(400px, half the combined width). The aria bounds are the pixel minimum rounded inward and recomputed at every width; they lock at 50 when 400px can't fit. A window-resize clamp is temporary and never overwrites the stored ratio. New **I-14 Narrow**: the window's minimum width is 640px. The two-pane minimum is 640px of combined pane width (a 704px window, or 760px with the server list). Below it the split collapses to the focused pane; the other pane's tabs stay in All tabs under "Other pane", and the split comes back on widening. Narrow-window rules 3 and 5 now agree. |
| 4 | ⌘W auto-repeat closing the window; call keys with no window | I-14 Nothing: Close Window fires only on a fresh press (`NSEvent.isARepeat` false). Native menu key equivalents go through I-15 and obey palette and menu modality. I-15 step 3: the call keys act "while Aulora is the active app". On macOS, Mute (⇧⌘M), Deafen (⇧⌘D) and Leave call are in a main-menu Call menu and in the Dock menu. |
| 5 | Drafts in documents vs the Terms | Terms and I-6 Drafts: conversation drafts and read state are shared per destination. A document's pending-comment draft is per document view, so duplicate document tabs share the model but not pending comments. A draft is its text, its attachments and its reply target. Send enables on text or an attachment. |
| 6 | Empty-pane wording | I-6 Shift+Enter / Mod+Shift+Enter (Jump and New tab) and I-8 Shift-click now say "(unless the pane is empty; see I-14 Empty)". I-14 Empty lists every destination-opening variant. With no current tab, the new tab becomes the pane's only tab. The mockup already behaved this way (`openInOtherPane`). |
| 7 | App shortcuts while a menu is open | New **I-4 Commands**: the shortcut closes the menu with Close semantics, then runs. Mute and Deafen run without closing it. This writes down what the mockup already did. |

Also: the Ctrl+E rationale is fixed. Ctrl+E is a Windows-only search alias because it is the Windows search-box convention. It is not a Linux OS grab, since GPUI doesn't read GTK key themes. The palette allow-list now names commands, not keys.

## Test fix (8)

Section 10 left the pointer over a tab. On a reused page, some Chromium builds deliver a `pointermove` at that position to the next document, which clears the default state's `.hovered` stand-in and breaks the thread-line checks (4 of 453 failed in one reviewer's environment). `go()` now opens a fresh page for every navigation, so no pointer position carries across. New checks cover layout resolution, rebind refusals, zoom and numpad matching, the FROZEN marker, the Ctrl+E wording and the open-item numbering. Two checks changed with the rules: the de/fr label check now runs as `?win` (Linux AZERTY drops Settings), and the Linux Ctrl+E label changed.

Headless Chromium ran **476 checks: 476 pass, 0 fail, no page errors** on three consecutive runs.

## Open items for Rust tests

The reviewers' additions are merged into the existing 16, deduplicated, grouped (Platform and OS · Keyboard · Navigation, tabs, drafts · Panes and layout · Find) and renumbered: **25 items**. Three of them record decisions still to make rather than behaviour to verify:
- closing the window during a call on Windows and Linux: tray or confirm (3);
- a pointer or palette path for next and previous tab (13);
- Find on Board, GitHub, Calendar and Meetings: no-op or feature search (25).

# 01g owner decisions (post-freeze)

On 16 December 2026 the owner decided the three open items that were product decisions rather than tests, and approved this amendment to the frozen `01g-ember-loam.html`. Later that day the owner answered the two tray questions left open under item 3 (last two rows). The FROZEN marker stays. The line below it reads **Amended 16 December 2026 with owner approval: items 3, 13, 25 decided; tray behaviour completed**.

| Old item | Decision | Spec | Now tested by |
|---|---|---|---|
| 3: closing the window during a call (Windows, Linux) | The window closes. Aulora keeps running in the system tray and the call continues. The tray menu offers Mute, Deafen, Leave call, Show Aulora and Quit. Quitting during a call asks for confirmation. | New **I-14 Window**, next to the macOS ⌘W rule. I-15 step 3 names the tray beside the macOS Call and Dock menus. | Open item 3 (Rust) |
| 13: next and previous tab had no pointer or palette path | "Next tab" and "Previous tab" are commands in the jump palette's Commands group. Each label shows the bound shortcut and follows the command registry. | I-6 Commands, I-7, the I-15 reachability rule (no exception left), and the shortcut table's Scope column. **Mockup:** `opt-16` and `opt-17` in the palette; Enter restores the return target, then runs `cycleTab`. | Open item 13 (Rust); 11 `owner 13` checks in the suite |
| 25: Find on Board, GitHub, Calendar and Meetings | Find searches within the feature and filters what is on screen: board cards, pull requests and issues, calendar events, the meeting list. | I-16 Scope: the fields matched per feature, per-item count, next and previous in reading order, Esc and ×, focus return, and the filter's limits (no fetching, the feature's own filters untouched). | New open item 26 (Rust); the mockup draws none of these views |
| 3 follow-up: Linux with no system tray (stock GNOME) | Closing the window during a call asks "Leave the call and close Aulora?". Cancel is the default button and the Esc action. Confirming leaves the call and quits. | **I-14 Window** rule 2 and the I-15 step 3 note. The same dialog covers a window close with the quit option on. | Open item 3: its "Decide:" is now test steps for the no-tray path (×, Alt+F4, the dash's close; Cancel, Esc and Enter keep the call; Leave and close exits) |
| 3 follow-up: closing the window outside a call (Windows, Linux) | Aulora keeps running in the system tray so notifications keep arriving. Settings gets "Quit Aulora when its window closes" (off by default). Where no tray exists, closing quits. | **I-14 Window** rules 1 and 2, read when the window closes; tray detection (Windows `Shell_NotifyIcon` and `TaskbarCreated`; Linux `org.kde.StatusNotifierWatcher` with a registered host); losing the tray while the window is closed reopens it; the option is disabled and shown on when there is no tray; macOS keeps I-14 Nothing. | New open item 27 (Rust): the close rule outside a call and tray detection per desktop |

The open items are now 27: old item 25 was split, so 25 covers Find in conversations and documents and 26 covers the feature views; 27 (a new "Window and tray" group) covers the close rule outside a call and tray detection. "Decide:" marks each question still open inside an item. There are three: whether the stored divider ratio is exactly 0.59 (21); whether the divider drag bar hides the connector (23); and a pointer path to Find in documents (25).

These rules follow from the decisions but were not spelled out in them, so the owner should confirm them: Leave call from the tray leaves Aulora in the tray; Cancel is the confirmation dialog's default button; and Find in a feature view searches only the view's current items. The tray follow-up adds three more for confirmation: the rule is read when the window closes, not at startup; the tray menu outside a call shows only Show Aulora and Quit; and if the tray disappears while the window is closed, the window reopens so Aulora is never running invisibly.

Headless Chromium ran **519 checks: 519 pass, 0 fail, no page errors** on three consecutive runs. That is 476 before, plus 11 palette checks and 12 spec checks for the first amendment, then 20 spec checks for the tray follow-up (19 tray rules and one check that neither tray question is still open). Five existing checks were updated to match the new text: the I-14 Window wording, the tray menu order, the I-15 step 3 wording, the amendment line and the open-item numbering (now 1…27).

# Design-refiner pass on the 01g GPUI shell

Input: the M0a GPUI port at `53bcdc38` (`rust/crates/ui-gpui`), judged against the frozen `01g-ember-loam.html` and against WCAG 2.2, Apple HIG, Fluent 2, Nielsen's heuristics and desktop conventions. 01g was not edited. Every value below comes from `rust/crates/tokens` and the 01g CSS. No new colors, sizes or weights were added.

## Changes

| Area | Change | Standard or rationale |
|---|---|---|
| Focus rings | `control()` and the paper sheet use `focus_visible`. A message row draws its inset ring only for keyboard focus. The row's surface 2 still follows focus within. | 01g `:focus-visible`, WCAG 2.4.7. Clicking no longer leaves a ring behind, as on macOS and Fluent. Keyboard focus still shows one. |
| Icon hover | Icon buttons, tab close buttons, the server add button and Share now switch their glyph to `TEXT` on hover. GPUI SVGs keep their own color and don't inherit it, so before this the background changed but the glyph didn't. | 01g `button:hover { color: var(--text) }` with `currentColor` icons. Nielsen: visibility of system status. |
| Action strip | Hover is surface 2 on the surface 3 strip, which was previously invisible. Buttons are square. Only the leading bottom corner is rounded, or both leading corners on the lifted strip. | 01g `.actions` and `.actions button:hover`. |
| Reactions | Unpressed pills have no fill. The pressed pill has a `TEXT_MUTED` border and `TEXT`. Pills use semibold `RAIL_TEXT`, a 4px gap and the 8px radius. Hover is surface 3 with text, replacing an accent border 01g doesn't use. | 01g `.reactions .pill`. |
| Reaction names | "Heart, 6, including you", "Flame, 3" and "Eyes, 2" replace the lowercase asset IDs ("heart, 6"). | 01g labels. WCAG 4.1.2 (name, role, value): the names read as words and say that the reaction is the user's own. |
| Directory names | "design-review, call in progress" (while the call is on) and "studio-leads, private". The wave and lock were the only cues before. | WCAG 1.1.1 and 1.3.1. Matches the 01g labels. |
| Directory rows | 12px icon gap. Medium base weight. Channel, @ and lock glyphs are 16px `TEXT_MUTED`, replacing 20px `RAIL_TEXT`. Group plus buttons are 28px. | 01g `.navrow`, `.navrow > .i` and the icon-button size rule. |
| Channel header | Padding is 16px at the start and 12px at the end, with an 8px gap. The list toggle is a 28px button, muted when the list is collapsed and in text color when it's expanded. The trailing tools are one group with a 4px gap. The member count is a 12px pill with a 4px gap. It previously had a −8px margin that pushed the pin icon into the "12". | 01g `.panehead`, `.tools-end`, `.members` and `.toggle-list[aria-expanded]`. |
| Call banner | Adds the 1px bottom border and a hover on Leave call. | 01g `.call` and the button hover. |
| Timeline rhythm | Date rule: 16px above, 4px below and a 16px line box. The New rule is semibold and no longer takes 24px. Names and the time gutter use 20px line boxes. The slip is 12px below the copy. Replies are 28px high with an 8px leading outset. | 01g `.date`, `.new`, `.message h2`, `.gutter`, `.slip` and `.replies`. Mira's block now sits within 4px of the mockup instead of 3–8px off. |
| Weights and copy | Names and the slip title are semibold (01g `h2`, `b` = 600), replacing bold. The slip meta now reads "PDF, 4.8 MB". | 01g base type and slip markup. |
| Composer | 16px leading padding. The tool row has a −4px outset. The placeholder now starts at x = 329, as in 01g, instead of 325. | 01g `.compose` and `.compose .row`. |
| Tabs | Inactive hover is surface 1 with text, replacing surface 3. The base weight is medium. The current tab in an unfocused pane uses `RAIL_TEXT`. The current tab covers the strip's bottom rule, so it joins its pane. | 01g `.tab`, `.tab.current` and `.tab:not(.current):hover`. |
| Server column | 40px buttons around 36px monograms with an 8px gap. The current monogram uses text color. The add button is 40px with a 20px plus. The old note about an outlined add tile was wrong: 01g has none. | 01g `.server-list`. |
| Drive header and toolbar | The crumb chevron is 12px and muted. Viewers overlap by 4px with a 2px surface 1 cutout, plus an 8px end margin. Share is muted, gets text color on hover and uses the 4px radius, replacing an invented accent-soft hover and the 8px radius. The pressed toolbar button uses `TEXT`, replacing `ACCENT_TEXT`. Paragraph is a 28px menu with 8px padding. Two rules now separate history, block style and inline formatting. | 01g `.crumbs`, `.viewers`, `.share`, `.tools` and `.rule-v`. |
| Fixtures | `controls.txt` and `focus.txt` carry the five new names. The screenshot pointer moved from y = 513 to 525 so it stays on Theo's follow-up line, which is what EMBER-LOAM.md describes, after the rhythm changes moved that line down. | Keeps the manifest, the focus replay and the hover connector capture in step. No tab stop was added or removed. |

## Left alone, deliberately

- **Theo's line copy.** It reads "Can we test the offline maps…", where 01g has "…test offline maps…". The text is part of the seeded message fixture pinned by `messages.sha256`, which is copied into qualification evidence runs. Changing it would invalidate existing evidence.
- **Theo's two lines in one row.** 01g has a head row and a grouped row. GPUI has one seeded row, so hover shades both lines. Splitting it changes the virtual list, the focus fixture and the row count.
- **Add reaction on Nina's row.** 01g has none there. Removing it takes a tab stop out of the 603-step focus replay. That fixture change belongs with the reader pass, not a styling pass.
- **Directory group headers.** In 01g they are disclosure buttons (`aria-expanded`). GPUI draws them as static text. Making them work adds collapse state and two tab stops. This is recorded as a gap in EMBER-LOAM.md.
- **Accessible names that only differ in wording.** For example, "Channel actions" vs "More channel actions", "Search messages" vs "Find in conversation", and "Toggle conversations" vs "Hide conversation list". The GPUI names are accurate: Search messages really focuses title-bar search, because Find is deferred (I-16). They are also stable element IDs used by the tests and the replay.
- **DM presence.** This pass used the AccessKit description and repeated the status in Theo’s name. The approved presence amendment below supersedes that behavior.
- **The focus ring's gap.** It is painted in surface 1, not left transparent. A GPUI box shadow can't leave a transparent gap. On chat and rail backgrounds the difference is a 2px band one step darker.
- **Glyph metrics.** Hinting, font widths, missing `letter-spacing: -0.02em` on headings, raster artwork and the read-only toolbar state all stay. EMBER-LOAM.md already lists these as renderer or fixture differences.

## Pass 1 amendments approved and applied on 17 December 2026

- **Tab close target.** Both renderers reserve 32 px for a 28 × 28 px button and a 4 px inset. The × remains 12 px. Hover and focus leave the title and neighboring tabs in place.
- **Liv Chen’s status.** Both directories show Away and expose “Liv Chen, Away”. The crescent keeps its amber `#f5c565` fill under the `--away` and `AWAY` tokens.

## Checks

`cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass, including the ignored offscreen screenshot test. `python3 -B -m unittest test_qualification` passes (94 tests). `bun run docs:check`, `python3 rust/qualify.py --check` and `(cd rust && python3 baseline.py --verify)` pass. The 01g browser suite reports 519 of 519. The `gpui-01g-{initial,switcher,server-list}` captures and comparisons were regenerated.

# Design-refiner pass 2 on the 01g GPUI shell

Input: `0e28e3bf..1d3f3f6b` (Astra's fixes after the first pass) at `1d3f3f6b`, judged against the frozen `01g-ember-loam.html` and against WCAG 2.2 AA. 01g was not edited. Every value below comes from `rust/crates/tokens` and the 01g CSS. Glyph colors were sampled from the committed 1440 × 900 captures, and the palette and account popover were captured temporarily for comparison (those captures are not committed).

## Changes in pass 2

| Area | Change | Standard or rationale |
|---|---|---|
| Disabled buttons | Forward and Send now draw their glyph in `TEXT_MUTED` at full opacity, replacing 50% opacity. Sampled: Forward `#626368` → 01g `#a2a3ac`; Send `#75767c` → 01g `#b0b1bb`. They stay out of the tab order and keep AccessKit `disabled`. | 01g `button[disabled] { color: var(--text-muted) }`. The disabled state is the missing hover and the AccessKit state, not a fade. |
| Channels and Direct messages disclosures | The toggle fills the row up to the plus button and gets the shared surface 3 hover with text ink. The chevron is `TEXT_MUTED`, replacing `RAIL_TEXT`, and turns to text on hover with the label. | 01g `.group-head .listhead { flex: 1 }` and `button:hover`. The pointer target becomes the full 32px row, not just the label. |
| Group-head plus buttons | Browse or create channels and New message use `TEXT_MUTED` glyphs (sampled `#b0b0b7` → 01g `#90919a`) with the same surface 3 hover. New `muted_button` shares `ink_button` with `tinted_button`. | 01g `.group-head > button[aria-label] { color: var(--text-muted) }`. |
| Palette | The panel has no padding. The query is a 48px field, inset 8px, on surface 1, with a 4px radius and a `CONTROL` border that becomes `FOCUS` plus a 1px ring while the query has focus. The list has 8px side and bottom padding. Options are 36px, with an 8px inset, a 12px gap, the 4px radius and medium weight, and get surface 3 on hover as well as when selected. Meta is regular and muted. Group headings are semibold, muted, padded 8/8/4, with line height 1.4 and 4px between groups. The footer is a 36px strip with a top rule and 16px insets. The palette centres over the area right of the 64px rail, not the whole window. | 01g `.palette`, `.palette-field`, `.palette [role="listbox"]`, `[role="option"]`, `[role="presentation"]` and `.palette-foot`. Before this, rows sat 4px low and drifted by about 2.6px per group, so Documents sat 12px low. Now every heading lines up within 2px. |
| Popover shadow | Menus and the palette use 0 8px 24px `SHADOW_RGBA`, replacing the action strip's 0 4px 8px. | 01g `.popover` and `.palette` `box-shadow`. |
| Account header | 16px horizontal inset (the popover's 4px plus `.who`'s 12px), replacing 12px. Eli Rowan is semibold, replacing bold. | 01g `.account .who` and `b { font-weight: 600 }`. The portrait now sits at the reference x. |
| Call banner | "Mira" is semibold, replacing bold. | 01g `.call b { font-weight: 600 }`. This was there before the splits. |
| Monograms | The title-bar, switcher and server-column monograms use Space Grotesk 700, replacing DM Sans 700. | 01g `.monogram { font: 700 var(--tiny) var(--display) }`. |
| Function size | The palette option row moved into `Shell::option` so `options` stays under 50 NLOC. | Codacy and Lizard limits. |

## Left unchanged in pass 2

- **Back history.** 01g seeds Back with "general" (`histOf(...).back.push(...)`) and disables Back once that history is used up. GPUI starts with no Back history, so Back is enabled but does nothing until you navigate, and it never disables. Matching 01g changes navigation behaviour and the history tests, not styling, and the initial Back state is part of the pinned `controls.txt` and focus replay. The same `disabled_button` will apply once history drives it.
- **Read-only document toolbar.** Undo, Redo and the formatting controls are all disabled in the fixture. 01g disables only Redo. EMBER-LOAM.md already records this as a fixture difference.
- **Popover row content.** The account status dots, device meta, separators, Settings shortcut and graphical switch, and the palette's option icons, portraits, badges, meta text and keycaps, need richer menu `Item` data. EMBER-LOAM.md lists them. Geometry that doesn't depend on that content now matches.
- **Disclosure collapse.** 01g draws both group heads as `aria-expanded="true"` and never collapses them. GPUI collapses each group per tab, which the 01g semantics allow. Collapse is not stored across restarts (open item 20).
- **Comparison file sizes.** The regenerated comparisons are a pixel-exact `hstack` of the 01g browser shot and the new GPUI capture (checked by raw-pixel hash). They are about 20 KB larger than the last ones only because of PNG encoder settings.

## Pass 2 amendments approved and applied on 17 December 2026

- **Disabled ink.** Back and Forward use muted ink when enabled and `CONTROL` (`#878791`) when disabled. The same disabled ink applies to empty-draft Send, Redo and all read-only formatting controls in 01g and GPUI.

## Checks for pass 2

`cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass, as does the ignored offscreen screenshot test. `python3 -B -m unittest test_qualification` passes (96 tests). `bun run docs:check`, `python3 rust/qualify.py --check` and `python3 rust/baseline.py --verify` pass, and the D10 baseline is still `0bd1208d`. The 01g browser suite reports 519 of 519. All 28 inputs pinned in `rust/evidence/m0a/inputs.txt` hash-verify unchanged, so nothing was re-pinned, and `messages.sha256` and the generator are untouched. Lizard (1.26.1) finds no function over 50 NLOC. The only file over 500 lines is the pinned `examples/summarize.rs` (548), which this pass didn't change. The `gpui-01g-{initial,switcher,server-list}` captures and comparisons were regenerated.

# Design-refiner pass 3 on the 01g GPUI shell

Input: `28cde908..f9c266d7` at `f9c266d7`. That range adds seeded Back history, the read-only toolbar that disables only Redo, and separate focus targets for duplicated roadmap views. It is judged against the frozen `01g-ember-loam.html` and WCAG 2.2 AA. 01g was not edited. Every value comes from `rust/crates/tokens` and the 01g CSS. Glyph colors are the brightest pixel per control in the committed 1440 × 900 captures.

## Changes in pass 3

| Area | Change | Standard or rationale |
|---|---|---|
| Toolbar glyphs | Undo, Redo, the Paragraph chevron, Bold, Italic, Underline, Insert link, Bulleted list and the Read only lock use `TEXT_MUTED`, replacing `RAIL_TEXT`. Bold stays `TEXT` while pressed. Sampled Undo `#c4c4cc` → `#b0b1bb`, which is the 01g value. | 01g `.tools { color: var(--text-muted) }` with `currentColor` icons. |
| Toolbar hover | The enabled buttons now switch their glyph to `TEXT` on hover, as well as the surface 3 fill. Before this, only the fill and the Paragraph label changed. Redo and the lock status have no hover. | 01g `button:hover { color: var(--text) }`. This is the pass 1 icon hover fix, applied to the buttons this range enabled. |
| Back and Forward | When enabled, Back and Forward use `muted_button` (`TEXT_MUTED` ink with the shared surface 3 and `TEXT` hover), replacing `RAIL_TEXT`. Sampled Back `#adadb4` → `#9c9da6`, the same as disabled Forward, because in 01g they are both `#a2a3ac`. The difference shows on hover and in the disabled state. | 01g `.window { color: var(--text-muted) }`. |
| Insert link announcement | The announcement is a polite status node with no visible toast. Only the call keys (Mute and Deafen) still draw the toast. Before this, Insert link drew the call toast in the bottom-right corner for 3 seconds. `Shell::announce` takes a `toast` flag, and the toolbar test checks both cases. | 01g announces Insert link through the visually hidden `#announce`. Its toast is only for Mute and Deafen. |
| Function size | The toolbar glyph moved into `format_icon`, so `format_button` is 43 NLOC instead of 48. | Codacy and Lizard limits. |

## Left unchanged in pass 3

- **Back announcement.** 01g announces "Opened general" when Back navigates. GPUI moves focus to the composer, which screen readers announce, and it makes no navigation announcements anywhere. Adding one only for Back would make navigation inconsistent. EMBER-LOAM.md I-1 already says announcements need reader testing.
- **Toolbar name.** The toolbar is named "Document formatting", where 01g says "Formatting". It is unchanged in this range, and its name is part of the pinned `controls.txt`.
- **Paragraph popup.** In both 01g and GPUI it says it has a listbox popup but opens nothing and has no `aria-expanded`. GPUI matches 01g, so that stays.
- **Drive header ink.** Comments and Document options still use `RAIL_TEXT` (sampled `#bbbbc3`, where 01g is `#b0b1bb`). This range changed only their IDs, so they belong to a later pass.
- **Duplicated roadmap views.** Each view has its own paper, anchor, task, header, toolbar and zoom IDs. Its paper and anchor focus rings are the existing paper and control rings. Tab order runs from the paper to that view's anchor, and the thread link works in both directions within a leaf. Nothing needed to change. The tests cover this.
- **Insert link wording.** "Insert link on the selection" matches 01g's message for a selection, and the fixture always has one.

## Pass 3 amendments approved and applied on 17 December 2026

- **Read-only formatting.** The reference opens in Editing. Append `?readonly` for the GPUI roadmap state. Both show Read only and disable all eight controls, including Undo and Redo. The group and every button explain “Read only. Editing isn't available for this document.” Insert link stays silent.
- **Toolbar focus.** Formatting is the sole horizontal toolbar. Tab enters at Undo on first use. Left and Right wrap through every item, including disabled items. Home and End jump to the edges. Re-entry restores the last enabled item in Editing or the last visited button in Read only. Message actions and the composer keep their individual stops because 01g gives neither a toolbar role. The 611-step replay includes a round trip through disabled Redo.

## Checks for pass 3

`cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass, as does the ignored offscreen screenshot test. `python3 -B -m unittest test_qualification` passes (100 tests). `bun run docs:check`, `python3 rust/qualify.py --check` and `python3 rust/baseline.py --verify` pass, and the D10 baseline is still `0bd1208d`. The 01g browser suite reports 519 of 519. None of the 28 pinned inputs changed, so nothing was re-pinned. `inputs.txt` still points at `70b0c598`, and `messages.sha256` and the generator are untouched. `gpui.txt` was refreshed from the new build in a separate evidence-only commit, as the runbook requires after a shell change, and then `qualification_inputs.py --verify` passes. Lizard 1.26.1 finds no function over 50 NLOC. The only file over 500 lines is the pinned `examples/summarize.rs` (548), which this pass didn't change. The `gpui-01g-{initial,switcher,server-list}` captures and comparisons were regenerated. Each comparison half matches its source capture by raw-pixel hash.

# Design-refiner pass on the 01g amendments

Input: `fc2bcdd5..af38d8bd` at `af38d8bd`. This range applies the five owner-approved amendments to `01g-ember-loam.html` and the GPUI shell. The pass reviews only those amendments and any regressions they caused. It checks the mockup and GPUI against each other and against WCAG 2.2 AA and the WAI-ARIA APG toolbar pattern. Colors come from `rust/crates/tokens` and the 01g CSS. Glyph sizes were compared on crops of the committed 1440 × 900 captures.

## Amendment review

| Amendment | 01g and GPUI | Standard |
|---|---|---|
| Tab close target | Both draw a 28 × 28 px button (`--s7`, `s(7)`) with a 4 px inset inside the reserved 32 px slot. The × stays 12 px. | Meets WCAG 2.5.8 without the spacing exception. |
| Away status | Both show Away and name the row “Liv Chen, Away”. The crescent uses `#f5c565` from `--away` and `AWAY`. GPUI drew the visible Away in tiny type, smaller than the 01g label. Fixed below. | — |
| Disabled ink | `CONTROL` (`#878791`) gives 5.0:1 on BG, 4.63:1 on the surface 1 toolbar, 4.42:1 on Chat and 4.14:1 on surface 2. Enabled muted ink is 7.73:1 on surface 1, and the two inks differ by 1.67:1. Disabled controls get no hover fill, no pressed fill and no ink change, but keep the focus ring. | WCAG 1.4.3 and 1.4.11 exempt disabled controls. Even so, the Paragraph text passes 4.5:1 and every glyph passes 3:1. |
| Read-only formatting | Both disable all eight controls (`aria-disabled`, AccessKit `disabled`), keep them focusable and give the toolbar and each button the description “Read only. Editing isn't available for this document.” 01g also sets the toolbar `title`, so pointer users get the reason as a native tooltip on any button. GPUI draws no tooltips anywhere in the shell, and the visible lock and Read only status give the same information. In Read only, Ctrl+K opens Jump from the paper or toolbar even with selected text. Insert link and Ctrl+Shift+L stay silent. | APG: disabled toolbar items stay focusable. |
| Roving focus | Both use `aria-orientation="horizontal"` and one Tab stop. Left and Right wrap, Home and End jump to the ends, and modified keys pass through. Re-entry restores the last enabled item in Editing (01g only) or the last visited item in Read only. Both start at Undo. | Matches the APG toolbar pattern. Wrapping and remembered focus are both optional behaviors that the pattern recommends. |

## Changes in the amendment pass

| Area | Change | Standard or rationale |
|---|---|---|
| Liv's Away label in GPUI | `label("Away")` replaces `tiny("Away")`, so the word takes the row's body size, weight 500 and `RAIL_TEXT`, which the 01g `.end` span inherits from `.navrow`. | Fidelity with amendment 2. The approved 01g text inherits the row font and is not tiny. |
| Redo shortcuts in Editing | `renderKeys` now skips only controls inside a read-only `.tools`, not every `aria-disabled` control. In Editing, Redo keeps `aria-keyshortcuts` (Ctrl+Y and Ctrl+Shift+Z), as it did before the amendment and as disabled Forward and Send still do. The toolbar sets `data-readonly` before the first `renderKeys` call, so the registry skips all formatting shortcuts, including the Ctrl+K alias. A browser check covers Editing. | This regression came from amendment 4. I-15 has every label and `aria-keyshortcuts` read from the registry, and the shortcut stays the same while the command is unavailable. |

## Left unchanged in the amendment pass

- **Bold in Read only.** Bold is still exposed as pressed but drawn without the pressed fill, as the approved amendment's CSS and GPUI both specify. No information is hidden from assistive technology, so WCAG 1.3.1 is met.
- **Repeated reason.** A reader hears the read-only reason on the toolbar and again on each button. The reason reaches the user wherever they land, and the approved amendment requires both.
- **Re-entry after Redo in Editing.** Returning focus to the last enabled item instead of Redo is a deliberate amendment choice. APG allows either.

## Presence wording approved and applied on 17 December 2026

The owner approved using the accessible name alone for direct-message presence. Both 01g directories and GPUI use “Mira Solen, Online”, “Theo Park, Online, 1 direct message”, “Nina Vale, Online” and “Liv Chen, Away”. When Theo’s unread count clears in 01g, the name becomes “Theo Park, Online”. The browser checks and GPUI manifest reject a duplicate description. Both versions name the account button “Eli Rowan, Online. Account and status”, matching the status menu.

## Read-only roadmap follow-up

Only an editable document with selected text can claim Ctrl+K for Insert link. The browser tests check for selected text before each Ctrl+K press and confirm that Jump opens from both the read-only toolbar and the document. The two checklist items expose their original checked states, skip Tab and ignore clicks and Space, matching GPUI.

## Checks for the amendment pass

The 01g browser suite passed 550 of 550 checks in three consecutive runs. Rust formatting, Clippy with warnings denied, workspace tests and all 101 Python qualification tests passed. The offscreen test reproduced all three committed GPUI captures byte for byte. Both Xvfb smoke runs reached frame 120.

The controls, focus sequence and reader protocol changed. `inputs.txt` now pins all 29 inputs to `7bd7dcf1`. The GPUI report records build `408a8519` against that pin. D10 remains at `0bd1208d`. The generator, `messages.sha256`, IME corpus, replay trace and assets are unchanged. `directory.rs` has 193 lines.

`bun run docs:check`, `python3 rust/qualify.py --check`, `python3 rust/baseline.py --verify` and `python3 rust/qualification_inputs.py --verify` passed.

# Design-refiner pass on M0b live mode

Input: `977ffd22..00c7b5ff` at `00c7b5ff`. This pass covers only the user-facing states that M0b added in live mode, where `M0B_ORIGIN` is set. Offline fixture mode is unchanged, and the offscreen test reproduces the three committed `gpui-01g-*` captures byte for byte. 01g defines none of these states. Its nearest patterns are the muted typing line above the composer, the polite `#announce` region with its toast, and per-message metadata beside the author name. The new states reuse those patterns with `TEXT_MUTED`, `DANGER` and `ACCENT_TEXT` from `rust/crates/tokens`, and they add no new chrome. They were also checked against WCAG 2.2 AA, Apple HIG and Fluent sending and failure patterns, and Nielsen heuristics 1 (visibility of system status) and 9 (help users recover from errors).

## M0b live states as found

| State | Before this pass | Problem |
|---|---|---|
| Sending | The optimistic row looked the same as a confirmed one. | Status was invisible (heuristic 1). |
| Queued before a session | Send cleared the composer, but no row appeared until the worker connected. | The message seemed to vanish. |
| Confirmed copy | It was deduplicated, but the row had no state to clear. | — |
| Rejected | A toast said "Message rejected. Check the session or operation ID." The row stayed and looked sent. | System jargon, no named message and no recovery (heuristic 9). |
| Connection | Nothing. The fixture line "Mira is typing…" stayed on screen in live mode. | False status, and no offline or reconnect signal. |
| Denied | "Access denied" toast, then an empty timeline. Send stayed enabled, and sends went nowhere. | No lasting explanation, and the composer still accepted messages. |
| Gutter | Every live row showed "Live" where 01g shows a time. | M0b rows have no timestamp, so the text was a placeholder. |
| Snapshot after a gap | `Reset` cleared optimistic rows that were still waiting. | Unsent messages disappeared until acknowledged. |

## Changes in the M0b live pass

| Area | Change | Standard or rationale |
|---|---|---|
| Per-message state | Tiny muted "Sending…" or "Waiting to send" sits beside the author name. A rejected message shows "Not sent" in `DANGER` and a "Try again" button. Confirmed messages show nothing. | HIG Messages ("Not Delivered" on the message) and Fluent/Teams ("Sending", "Failed to send" per message). 01g puts message metadata on the name line. |
| Try again | Resends the same text under a new operation ID, because a rejected ID is final. The row keeps its place and moves to Sending. Focus moves to the message because the button leaves. The target is 24 px tall inside the 20 px name line. | Heuristic 9. WCAG 2.5.8 target size and 2.4.3 focus order. |
| Immediate row | Send inserts the row at once, before the worker has a session. The worker's echo and the confirmed event reconcile it in place. Rows still waiting survive a snapshot, and saved outbox operations reappear after the snapshot on restart. | Heuristic 1. No reordering or loss on reconnect. |
| Storage stall | After two failed queue reads, affected rows say “Waiting for storage…” and the status line explains automatic recovery. After ten seconds the line turns red and asks the user to check storage. Recovery is announced when messages are waiting. See [the stalled queue](shots/gpui-m0b-stalled.png). | WCAG 4.1.3. The status text distinguishes queued messages from an unconfirmed save. |
| Connection line | In live mode, "Connecting…", "Offline. Trying to reconnect…" or a lock icon with "You don't have access to this channel" replaces the fixture typing line. It is empty when online, and its height is fixed, so nothing moves. | Heuristic 1. It reuses 01g's status-line slot and type. |
| Announcements | The polite region and toast say "Connection lost. Messages will send when you reconnect.", "Back online", "Message not sent. Use Try again on the message to resend it." and "You don't have access to this channel". They announce on transitions only, never on each retry, and never on the first connection. Too long and queue full each get their own message. | WCAG 4.1.3 status messages. The errors name the problem and the recovery. |
| Accessible names | A live row is named "Mira Solen, sending. …", "…, waiting to send. …" or "…, not sent. …". A confirmed row is named "Mira Solen. …". | WCAG 1.3.1 and 4.1.2. List navigation reads the state with the text. |
| Denied composer | Send is disabled, and Enter announces the denial instead of queuing. | Error prevention (heuristic 5). |
| Gutter | Live rows leave the gutter empty instead of showing "Live". | M0b rows have no timestamp to show. |
| Tokens | Contrast tests now cover `DANGER` and `ACCENT_TEXT` on surface 3, the hovered or focused message fill. | WCAG 1.4.3. |

`chat.rs` is a pinned qualification input, and the name-line hook lives there. The one-call change returns nothing in fixture mode. The inputs were re-pinned in a separate commit after this one, as `rust/README.md` requires. `gpui.txt` was then refreshed in an evidence-only commit.

## Left unchanged in the M0b live pass

- **Fixture chrome in live mode.** The call banner, member count, channel list and hover action strip (React, Reply, More actions) are still fixtures. The runbook says the surrounding UI remains fixtures, and this pass covers only the states M0b added.
- **No timestamps.** The protocol row has no time. The local receive time would be wrong for snapshot rows, so nothing was invented.
- **No text dimming on pending rows.** Many clients fade pending text, but that would drop body copy below 4.5:1. The label beside the name carries the state instead.
- **Measurement path.** The `insert`, `visible` and `screen` diagnostics and the Xvfb frame marker are unchanged. A confirmed copy still logs nothing, so the M0b reducer's one-insert-per-ID rule holds.

## Owner proposals from the M0b live pass

1. **Discard for a failed message.** Try again is the only recovery. Removing the row would need a timeline splice and renumbered stable IDs, so a "Delete" next to Try again is left for a later milestone.
2. **Read-only composer after a denial.** The composer stays visible but no longer sends. Fluent and Slack replace it with a notice such as "You can't post in this channel". 01g should define that state before GPUI draws it.
3. **Add the states to 01g.** If the owner adopts these states, 01g should add a sending row, a failed row and an offline line so the reference stays the source of truth.

## Checks for the M0b live pass

`cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass. The server integration test ran against a disposable Postgres 17.11 container. Five new live-state tests drive a scripted client. They cover the optimistic row and its reconciliation, a failure followed by Try again, a snapshot that keeps waiting messages, connection announcements, and a denial that blocks sending. `python3 -B -m unittest test_qualification` passes (101 tests). `bun run docs:check` and `python3 rust/baseline.py --verify` pass, and D10 is still `0bd1208d`. The 01g browser suite reports 550 of 550. Measured function sizes stay under 50 NLOC, and no changed file exceeds 500 lines. The offscreen test wrote `shots/gpui-m0b-{connecting,delivery,stalled,offline,denied}.png` from a scripted connection.

# Design-refiner pass on live unread and jump-to-latest

This pass reviews the live reading behaviour added in `4d87af2b..10316454`: a preserved reading position, the unread count, the New line, the jump-to-latest control, coalesced announcements, rows that never take focus, and manual retries at the tail. It checks them against 01g, Apple HIG, Fluent, Slack/Discord-class chat, WCAG 2.2 AA and Nielsen's heuristics. See [the unread state](shots/gpui-m0b-unread.png) and [the New line](shots/gpui-m0b-divider.png).

## What 01g defines for unread and jump

- **The New line.** `.new` is a 1px `--accent` rule with a semibold tiny "New" label in `--accent` at the right end. It ends a message group. GPUI's live divider calls the same `rule(true)` that draws the fixture's New line, so it matches 01g and adds no new drawing code. It sits above the first unseen message.
- **The read rule.** "The New line is drawn on first view in either pane, and stays until that conversation is left."
- **The Ember rule.** Ember is for focus and for things addressed to you, plus the New line. Plain unread is graphite, the text color.
- **No jump control.** 01g has none. The closest patterns are the typing line (tiny, muted, in the row above the composer) and the elsewhere chip (a low-key chip that keeps a number beside its label).

## Changes in the live unread pass

| Area | Change | Basis |
|---|---|---|
| Jump control color | The "N new messages ⌄" label is `TEXT` (graphite) instead of `ACCENT_TEXT`. Hover changes only the fill, from surface 2 to surface 3. | 01g's Ember rule: these are other people's ordinary messages, not mentions. Ember now marks only the New line and focus here. `TEXT` on surface 2 and surface 3 passes 4.5:1, and the token tests cover the surface-3 pair. |
| New line persistence | Reading, by scrolling to the bottom or using the jump control, clears the count but no longer removes the New line. It stays until the conversation is reset or left. A new unread run, which starts after the previous one was read, moves the line to its first message. | 01g read rule. Slack and Teams keep the "New messages" line after a jump, so the reader can see where the run began (heuristic 6, recognition over recall). Removing it also shifted content under a reader who had just caught up. |
| Count cap | The label and announcement say "1 new message", "N new messages" up to 99, then "99+ new messages". | Badge convention in Slack, Discord, Teams and iOS. It keeps the status-row control a stable width. The visible text starts the accessible name ("99+ new messages. Jump to latest"), which meets WCAG 2.5.3, Label in Name. |

Only `chat/live/arrivals.rs` and its tests changed. `chat.rs`, the qualification inputs and the fixture drawing are untouched. The three `gpui-01g-*` screenshots and the other five M0b screenshots were re-captured and are byte-identical. `gpui-m0b-unread.png` and `gpui-m0b-divider.png` were re-captured for the graphite label.

## Left unchanged in the live unread pass

- **Placement.** The control sits right-aligned in the fixed 32 px status row above the composer, aligned to the composer's 24 px inset. It is part of the layout, not floating, so it never covers the composer or the last message, and showing it moves nothing. This works where a floating pill over the timeline (Discord, Teams) would cover the last line.
- **Name, role and keyboard.** It is a button named "N new messages. Jump to latest", drawn with 01g's shared control focus ring (4 px Ember, 2 px surface gap). It comes just before the composer in the tab order, so Shift+Tab from the composer reaches it. Enter or a click scrolls to the end and returns focus to the composer, which matches Slack. It is 24 px tall, which meets WCAG 2.5.8, and wider than that.
- **Announcements.** "N new messages" is spoken once per one-second batch in a polite status region. Your own messages are never counted or announced. A burst is one announcement, never one per row, which meets WCAG 4.1.3 without chatter. Wording names the count only, because the region speaks for the conversation in view.
- **When the count clears.** The count clears when the reader reaches the bottom by any means, because the 8 ms poll checks the pinned position, or when they use the control. Arrivals while pinned follow the tail and are never counted.
- **Focus.** Live rows never take focus, and a manual retry moves its existing focus handle to the tail. Both are correct and unchanged.
- **Divider placement on jump.** The line sits above the first unseen message and stays put when the reader jumps or scrolls down, as above.

## Owner proposals from the live unread pass

1. **Separator semantics for the New line.** 01g gives `.new` `role="separator"` and the name "New messages". GPUI's shared `rule()` has neither, in the fixture or in live mode, and it lives in the pinned `chat.rs`. A future pass could add the role and name, or prefix the first unseen row's name with "New messages." so list navigation reads it. Either needs a re-pin.
2. **An Ember count when the run mentions you.** If a run includes an @mention, the 01g Ember rule would allow an Ember count badge beside the label. M0b has no mention data, so this waits for it.
3. **Add the control to 01g.** If the owner adopts it, 01g should draw the jump control in the typing row, with its graphite style and 99+ cap, so the reference stays the source of truth.
4. **Window focus in the read rule.** 01g marks a conversation read only while the window has OS focus and nothing modal covers it. The live count clears on position alone. Applying the full read rule needs window-activation state, which M0b doesn't model yet.

## Checks for the live unread pass

These pass: `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` with the ignored offscreen screenshot tests, `python3 -B -m unittest test_qualification` (101 tests), `bun run docs:check` and `python3 rust/baseline.py --verify`. D10 is still `0bd1208d`.

There are two new live tests. One checks that the New line outlives reading and moves with the next unread run. The other checks the count wording and the 99+ cap. The burst test now expects the New line to stay after the keyboard jump. Lizard 1.26.1 finds no function over 50 NLOC in the changed files, and both changed files are under 200 lines.

None of the qualification inputs changed, so nothing was re-pinned and `inputs.txt` still points at `e4d04c09`. The shell build changed, so `gpui.txt` was refreshed in a separate evidence-only commit, after which `qualification_inputs.py --verify` passes.

The M0b evidence is bound to `0a6990d2`, and `crates/` is an M0b input tree, so `m0b/provenance.py --verify` reports it as stale until the Xvfb and supplemental M0b evidence is recorded again on this build.

The 01g browser suite reported 546 of 550 in two runs on a loaded host (load average 15 to 23). The same four pointer-timing checks failed both times: 11, the resting-pointer stand-in, and 16, three thread-line hover checks. This pass didn't change `01g-ember-loam.html` or its tests.

## Live reading and Chromium verification on 18 December 2026

The GPUI tests on `b1913a37` cover the changes below. The measurement
commit `5ebc6ec2` adds the GPUI results with the same build inputs.

- Design keeps the first unseen message when arrivals or a reconnect
  occur while away. On return, the New line and the count share that
  history. Leaving the last displayed Design view removes the line.
  In a collapsed split, only the focused pane is displayed.
- At the bottom, the list follows new messages. With unmeasured history,
  the final row must be fully inside the viewport or keyboard-focused.
  A single visible pixel leaves the scroll anchor alone.
- An automatic scroll waits for the message body's paint bounds to
  intersect the content mask. An arrival above a backlog of pending
  or failed rows keeps its count until painted. Jump to latest reveals
  the first such unread row so the user can read it above the backlog.
- An acknowledgement places a local row at its server sequence even
  when the echo is missing. The next snapshot can prune that row like
  any other committed history. Only the stream advances the read history.

**Backlog proposal for owner review.** Keep every queued and failed row
available for now. If long queues interfere with reading, consider a
collapsible summary with separate waiting and failure counts, keyboard
access to individual failures and retry, and an announcement on each
change of state. No cap or collapse was introduced in this pass.

The unmodified 01g suite passed **550/550** with Playwright driving the
full Chromium executable (159.0.8154.6, Linux, headless, 1440 × 900).
The separate Chromium Headless Shell of the same version passed 547/550
and then 546/550. Both shell runs missed the three section 16 checks for
the connector path, tick and anchor ring. The second also missed the
section 11 resting-pointer stand-in. Neither executable logged page errors.

A fresh-page event probe repeated three times per executable. In each
shell probe a trusted pointer move at (0, 0) cleared the simulated hover
on `offline-maps` before the assertion. In all three full Chromium probes
the stand-in remained and there was no such move. That difference
explains why the shell can lose the initial hover and its thread styling.
The fixture and assertions were unchanged.

# Design-refiner pass on live reading, 18 December 2026

Input: `4247f905..e8180cf6` at `e8180cf6`. This pass reviews how live mode marks messages read. It covers the New line across reconnects and snapshots, hidden and collapsed panes, unread rows behind a pending backlog, the pinning threshold, the graphite count and its 99+ cap, the jump control, polite announcements, and sequence ordering. The reference points are 01g's read and Ember rules, Slack, Teams and iMessage conventions, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** `rust/evidence/m0b/inputs.txt` pins the `crates` tree, so any edit under `rust/crates` makes `m0b/provenance.py --verify` fail with "stale M0b input trees". The fixes would then need a new M0b Xvfb and supplemental recording, which this pass may not trigger. The four defects below are therefore recommendations for the next change that re-records M0b. Each one was reproduced with a throwaway test against `e8180cf6`, and the test was deleted afterwards.

## Defects found and left for the next M0b recording

| # | Severity | Where | What happens | Expected | Recommended fix |
|---|---|---|---|---|---|
| 1 (fixed in `22d8ec2b`) | Medium | `rust/crates/ui-gpui/src/chat/live/arrivals.rs:160-166` (`update_conversation`) | The reader is scrolled up, a message arrives, and they leave Design and come back without reading it. The status row still says "1 new message", but the New line is gone (`first` is `None`, unread is 1). The line only comes back if another message arrives. | 01g draws the New line "on first view in either pane". Slack and Teams draw "New messages" above the oldest unread message whenever you open a conversation that still has unread messages. A count that points to no line breaks heuristic 4 (consistency) and 6 (recognition). | When the conversation goes from hidden to shown and `first` is `None`, set `first` to the oldest unread message. Leaving still clears a read run's line, so `collapsed_pinned_duplicate_cannot_read_or_hold_the_divider`, which checks `first` while away, stays valid. Add a return-with-unread test. |
| 2 (fixed in `22d8ec2b`) | Medium | `chat/live/reconcile.rs:142-146` → `arrivals.rs:239-254` (`incoming_row`) | A message from the signed-in author that was sent on another device and arrives fresh is counted, gets the New line above it, and is announced as "1 new message". The live unread pass recorded that "your own messages are never counted or announced", but that only holds on the device that sent the message. | Slack, Teams and iMessage never mark your own messages unread on any device. Slack also treats posting as having caught up. | In `incoming_row`, skip counting, the divider and the announcement when `row.author == client.author`. Optionally, also mark earlier unread messages read, because sending implies the reader has caught up. That is a product decision, listed under owner proposals. `duplicate_views_share_read_position_until_the_last_leaves` and `overlapping_snapshot_keeps_anchor_focus_divider_and_pending_speech` use a `mira` "Other device" row as an unread arrival. Change that row's author to `theo` so the tests still check the same reading behaviour. |
| 3 (fixed in `22d8ec2b`) | Medium (accessibility) | `arrivals.rs:254` (`live.arrivals.announce`, called unconditionally) | With General in view, or after a server switch, a Design arrival still announces "1 new message" in the polite region. The wording only works for the conversation in view, so a screen reader user hears that General has a new message. | WCAG 4.1.3 requires a status message to report a status accurately. Slack and Teams only announce messages from the conversation in view. Other conversations update their sidebar badge and send a notification. | Announce only while Design is shown in a displayed pane, which `showing_design` already computes. Alternatively, name the channel when it is not in view ("1 new message in Design"). The first option matches 01g, where the sidebar's unread state carries conversations not in view. |
| 4 (fixed in `22d8ec2b`) | Low | `arrivals.rs:106-117` (`Timeline::pinned`) | When history is unmeasured, `is_scrolled_to_end()` returns `None`, so the fallback requires the whole final row inside the viewport. A final row taller than the viewport (a long paste, or any message in a short split pane) can never meet that. A reader scrolled exactly to its bottom edge (bottom 294 px = viewport bottom 294 px) is not pinned, so the next arrival does not follow and is counted as unread. | Chat apps follow when the end of the conversation is visible, whatever the row's height. | Pin when the final row's bottom edge is inside the viewport: `b.bottom() > viewport.top() && b.bottom() <= viewport.bottom()`. A single pixel of the row's top still does not pin, so `one_pixel_of_last_row_does_not_pin_or_mark_read` passes unchanged. Add a tall-row test. |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| The New line survives reconnects and snapshots | Kept. `Reading::retain` keeps the line on a surviving message and moves it to the first remaining unread message when the server drops it. That matches Slack's behaviour after a reconnect and the 01g read rule. |
| Hidden tabs, inactive servers, detached views and the unfocused pane of a collapsed split cannot mark messages read | Kept. Only content on screen counts as read (Teams, Slack, 01g). The count and the first unseen message are shared per conversation, so any displayed duplicate view reads for all of them. The last displayed view to leave removes the line. That fits the 01g rule "stays until that conversation is left". |
| Unread rows behind a pending or failed backlog stay unread until painted | Kept. A painted message body inside the content mask is the only evidence the message was seen. Automatic following is a scroll request, not proof that the message appeared. This prevents silent false reads. |
| The jump control scrolls to the first unpainted unread message above a backlog, not to the tail | Kept, as recorded in the 18 December entry. It reveals the newest message from others, which is the one the reader cares about. The accessible name "Jump to latest" is slightly loose in this case but stays truthful. A backlog summary is still an open owner proposal. |
| A single visible pixel of the last row does not pin | Kept. Following the tail when only a pixel of the last row is visible would scroll a reader who had just scrolled up. Defect 4 covers tall rows only. |
| Graphite count, plural wording, 99+ cap, 24 px target, Shift+Tab from the composer, Enter returns focus to the composer | Kept, as recorded in the live unread pass. |
| Polite announcements in one-second batches that name only the count | Kept, apart from defect 3's scoping. The batch clears `spoken` before each new message, so the same count spoken twice is still a change the screen reader announces. |
| Confirmed rows ordered by server sequence, pending rows at the tail | Kept. Slack, Teams and iMessage pin your own unconfirmed messages to the bottom and settle them into order on confirmation. `move_live` keeps the reader's anchor and focus when a row moves. |

## Owner proposals from the live reading pass

1. **Sending clears earlier unread messages.** Implemented in `8f61ffe0`. When the reader posts, on this device or another, should earlier unread messages count as read? Slack does this. The reader has to be in the conversation to post, so it is a strong signal that they have caught up. It extends defect 2.
2. **Separator semantics again (live unread pass, proposal 1).** Implemented in `8f61ffe0`. The New line now survives reconnects, so it carries more meaning, but screen reader users still can't reach it. Add `role="separator"` and the name "New messages", or prefix the first unseen row's name with "New messages", in the change that re-pins `chat.rs`.
3. **Window focus in the read rule (live unread pass, proposal 4).** Implemented in `8f61ffe0`. Rows painted in an unfocused window are counted as read.

## Checks for the live reading pass

On `e8180cf6` with a clean tree:

- `cargo test -p aulora-ui-gpui --locked`: 72 passed, 0 failed, 3 ignored in the unit suite, and 1 and 7 passed (1 ignored) in the other targets.
- `python3 -B m0b/provenance.py --verify`: verified the executables for archived build `5ebc6ec2` and exited with status 0.
- `cargo fmt --check` and `cargo clippy` were not rerun because no Rust file changed.

The four probe tests ran once, printed the states described above, and were deleted. No screenshots, control manifest or focus replay changed.

## Resolution on 19 December 2026

All four defects and the three owner proposals above are fixed. The defects landed in `22d8ec2b` and the owner decisions in `8f61ffe0`. Commit `602475a3` re-pins the qualification inputs for the changed `chat.rs`, control manifest and reader protocol. `c7a0b2ed` refreshes the GPUI evidence, and `82308797` archives the M0b series on that build.

| Item | Status | Change | Regression test (`rust/crates/ui-gpui/src/chat/live/tests/read_state.rs`) |
|---|---|---|---|
| Defect 1, New line on return | Fixed in `22d8ec2b` | `update_conversation` places the line above the oldest unread message when a conversation becomes displayed again with no line. | `returning_with_unread_messages_draws_the_new_line_above_the_oldest` |
| Defect 2, own posts from another device | Fixed in `22d8ec2b` | `apply_row` skips counting, the line and the announcement for rows by the signed-in author. The two continuity tests now use a `theo` "Other device" row. | `own_posts_from_another_device_are_never_unread_or_announced` |
| Defect 3, announcements out of view | Fixed in `22d8ec2b` | `incoming_row` announces only while Design is displayed, and leaving the conversation drops a pending batch. | `arrivals_are_announced_only_for_the_conversation_on_screen` |
| Defect 4, tall final row | Fixed in `22d8ec2b` | With unmeasured history, `Timeline::pinned` accepts a final row whose bottom edge is inside the viewport. `one_pixel_of_last_row_does_not_pin_or_mark_read` still passes. | `final_row_taller_than_the_viewport_pins_at_its_bottom_edge` |
| Proposal 1, sending clears unread | Implemented in `8f61ffe0` | A local send, or the signed-in author's post from another device, marks every earlier message read and clears the line and count. A later run from others starts a new line. Announcements are unchanged. | `sending_reads_earlier_messages_and_clears_the_new_line`, `snapshot_with_an_own_post_reads_only_the_rows_before_it` |
| Proposal 2, separator semantics | Implemented in `8f61ffe0` | The New line, live and fixture, is a separator named "New messages" with no value, action or tab stop. AccessKit has no Separator role; like Chromium it maps ARIA `separator` to `Splitter`, which AT-SPI and UIA report as Separator and macOS as a splitter. The manifest lists `row.999.new`, and the reader protocol covers it. | `new_line_is_a_named_separator_without_actions`, manifest states |
| Proposal 3, window focus | Implemented in `8f61ffe0` | Messages count as read only while the window has OS focus. While unfocused, paint evidence is discarded and followed arrivals become unread under a New line. When focus returns, the shell repaints and rows visible then are read. | `unfocused_window_keeps_arrivals_unread_until_focus_returns` |

The 01g reference is unchanged. The three `gpui-01g-*` captures and all seven `gpui-m0b-*` captures were re-taken and match the checked-in PNGs byte for byte, so the separator role adds no pixels.

### Checks for the resolution

On `c7a0b2ed`: `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --locked --workspace --all-targets` pass, including the server integration test against PostgreSQL 17.11. `aulora-ui-gpui` has 80 unit tests passing and 3 ignored. The 8 new read-state tests each fail when their fix is reverted. `faults.py`, `recovery.py`, the M0b unit tests (39), `test_qualification` (101), `cargo xtask license-drift`, `cargo deny check licenses`, the license digest binding, `baseline.py --verify`, `qualification_inputs.py --verify`, the M0c tests (15) with `m0c/run.py --verify` and `bun run docs:check` pass. Lizard 1.26.1 finds no function over 50 NLOC in the changed files, and no changed file exceeds 500 lines.

**M0b is not qualified on this build.** The [series](../../rust/evidence/m0b/read-state.md) recorded 27 attempts. Mira completed 3/3 and trial 3 was clean. Theo completed 24/24, but every run had a scheduler warning or contention while other workloads ran on the shared host. Strict provenance with `--require-retained` therefore fails. Without that flag it also failed, because `m0b/provenance.py` pinned stale trees for the historical pair. Build `975142b7` replaces that pin with a tree record in the ledger bound to Git history. Its [registered series](../../rust/evidence/m0b/retained-binding.md) also found no clean pair in 12 attempts, so strict verification now passes only without `--require-retained`.

# Design-refiner pass on the read-state fixes, 19 December 2026

Input: `22d8ec2b` (four read-state defect fixes) and `8f61ffe0` (owner decisions A, B and C), reviewed at `e8ada992`. Decisions A, B and C are binding and are not reopened here, except where question 3 asks whether B's VoiceOver wording can improve. The reference points are 01g's read rules, Slack, Teams, Discord and iMessage conventions, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** An edit under `rust/crates` makes the M0b inputs stale and needs a re-recorded series. The defects below are recommendations for the next change that re-records M0b. Each was reproduced with a throwaway test appended to `chat/live/tests/read_state.rs`. The test file was then restored with `git checkout`.

Paths below are relative to `rust/crates/ui-gpui/src/`.

## Defects found and left for the next M0b recording

| # | Severity | Where | What happens | Expected | Recommended fix and test |
|---|---|---|---|---|---|
| 5 | High | `chat/live/arrivals.rs:313-315` (`incoming_row` → `arrive`), `chat/live/arrivals.rs:61-63` (`consume`, pinned rule) | The reader leaves Design while at the bottom, which is the usual way to leave a conversation. 20 messages arrive. While Design is hidden its list stays at the end, and arrivals get no paint watch because they are neither followed nor behind a backlog. On return the first `consume` sees a pinned view and clears every unread message without a paint watch. Probe: the count went from 20 to 0 on the first frame back. Only `row.2035`–`row.2043` were rendered. `row.2024`–`row.2034`, including the row that carries the New line, were never on screen. The reader lands at the tail with no count, no jump control and the line out of view above. Defect 1's fix draws the line but cannot help, because the count is already gone. | 18 December kept the rule that a painted message body is the only evidence that a message was seen. Slack's default ("start me where I left off"), Teams and Discord open a conversation with unread messages at the New line. The newest message is one jump below. Silently skipping 11 messages breaks heuristic 1 (visibility of system status) and the app's own read rule. | (a) Arrivals while the conversation is not displayed get a paint watch: `read.arrive(seq, id, *draft == key && following, behind \|\| !showing)`. (b) In `update_conversation` (`chat/live/arrivals.rs:192-195`), when a view returns with unread messages and its first unread row is above the viewport, scroll it to that row (`ListOffset { item_ix, offset_in_item: px(0.) }`). The New line then sits at the top with newer messages below, and the down-pointing "Jump to latest" stays truthful. Test `returning_to_a_conversation_left_at_the_bottom_keeps_unseen_arrivals_unread`: reset, paint, go to General, insert 20, return. Assert that the `.new` node is rendered and that the count equals the unpainted arrivals. |
| 6 | Medium | `chat/live/reconcile.rs:116-120` (`arrival` → `follow`), `chat/live/arrivals.rs:250-262` (`jump`) | Decision C makes this the common case. The window is unfocused while the reader is at the bottom, and 20 messages arrive. The view keeps following, so on refocus the 9 visible rows are read and 11 stay unread above the viewport. The status row says "11 new messages" next to a down chevron, and its name ends "Jump to latest". Activating it scrolled the view **up**, from the end to row 24 (probe). | A control's name and icon say where it goes (WCAG 2.4.6, heuristic 2). Slack and Teams put "N new messages" with an up arrow at the top when unread messages are above the viewport. | While the window is inactive, stop following once the first unread row would scroll above the viewport, and keep that row at the top instead. On refocus the reader sees the New line first and newer messages below. That is the same landing as defect 5, and no new 01g visuals are needed. A smaller alternative is to name the control "N new messages. Jump to first new message" and use an up icon whenever `jump` targets a row above the viewport. That changes frozen 01g visuals, so the anchoring fix is preferred. Test `refocus_after_a_burst_lands_on_the_new_line`: unfocus, insert 20, refocus, then assert that the `.new` node is rendered and that `jump` moves down. |
| 7 | Medium (accessibility) | `chat.rs:374` (`message_row` → `.aria_label(info.label)`), `chat.rs:393-395`, `chat/live/delivery.rs:227` | Message rows are Tab and arrow-key stops. The New line is a non-focusable child of the first unseen row, so a keyboard user moving by focus hears only the row's name. Probe: focus on the first unseen row speaks "Theo Park. Second", with no "New". Decision B's separator is reached only by object or browse navigation. Even there it is read after the row's name, so the first unseen message is heard before the line that marks it. | Screen reader users moving message by message need the same cue sighted users get from the line (WCAG 1.3.1 Info and Relationships, 2.4.6). | While `reading.first == Some(msg.id)`, and for the fixture row 999, prefix the row's accessible name with "New messages. ". Keep B's separator for object navigation. The prefix is the only form spoken on focus by VoiceOver, NVDA, JAWS and Orca. An AccessKit `description` reaches VoiceOver only as a delayed hint. This changes `fixtures/controls.txt`, `fixtures/reader.md` and the M0a manifest, so it belongs in a re-pinning change. Test `first_unseen_row_name_starts_with_new_messages`: assert the prefix on that row only, and its removal when the reader leaves. |
| 8 | Medium | `navigation/directory.rs:44-71` (`directory_item`) | After defect 3, Design arrivals are not announced while Design is out of view, and the 18 December recommendation for defect 3 relied on "the sidebar's unread state" to cover that. The sidebar has no live unread state. Probe: with General shown and one unread Design message, the sidebar item reads "design-review, call in progress", is not bold, and has no unread marker. Sighted and screen reader users both have no cue until they open Design. | 01g marks unread conversations in the sidebar with bold text and ", unread" (the `general` item already does). Slack, Teams and Discord all do the same. | When `route == DESIGN` and `self.reading()` has unread messages, apply the same bold weight and `TEXT` colour as `general`, and append ", unread" to the name ("design-review, call in progress, unread" during a call). Test `sidebar_marks_the_live_conversation_unread_while_away`. This is also the answer to the dropped-batch question below. |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| The New line returns above the oldest unread message, stays after the run is read until the reader leaves, and a later run from others starts a new line | Kept. This matches the 01g read rule and Slack, Teams and Discord. Defect 5 is about the count and landing position, not the line's placement. |
| Own posts from another device are never unread, and they catch up the reader. A displayed New line disappears when the phone post arrives | Kept. Slack, Teams and iMessage sync read state across devices, and posting anywhere means the reader has caught up. Removing the line is a 16 px change inside one row. |
| Leaving drops the pending one-second batch | Kept. The wording names only a count, so it is accurate only for the conversation on screen (WCAG 4.1.3). Replaying it on return would compete with the speech for the destination's focus. Persistent cues carry the state instead: the jump control's name, and the sidebar once defect 8 is fixed. See question 1. |
| With unmeasured history, a tall final row pins when its bottom edge is inside the viewport (`chat/live/arrivals.rs:131-139`) | Kept. A sliver of the row's top still does not pin. The comparison `b.bottom() <= viewport.bottom()` is exact, and the test only runs at scale 1. If a 1.25× or 1.5× display misses the follow by a fraction of a pixel, add a 0.5 px tolerance. No such failure was observed. |
| Decision A while an announcement is pending: sending clears the count and line, and the batch still says "2 new messages" | Kept. For screen reader users this is the only cue that others posted while they were typing, and it is true: those messages did arrive. Cancelling it would make decision A silent for exactly the users who could not see the arrivals. |
| Arrivals between Enter and the durable save are read by the send (`chat/live/delivery.rs:118-120`, `caught_up(i64::MAX)`) | Kept. Probe: one arrival after Enter went from 1 to 0 on `Saved`. The send reveals the tail (`delivery.rs:127`), so those rows are on screen, and the bottom rule reads them anyway. Recording `head` at Enter would matter only if sending stopped revealing the tail. |
| Retrying a failed message does not catch up the reader | Kept. A retry resends text written earlier, so it is not new evidence that the reader has caught up. |
| Reading requires window focus, and refocus reads what is visible on the first focused paint (`chat/live/arrivals.rs:52-71`, `chat/live.rs:261`, `lib.rs:290`) | Kept as decision C. Slack marks messages read on focus in the same way. A window watched on a second monitor without focus accumulates a count. That is inherent in C, and the count clears on focus. Defect 6 covers bursts taller than the viewport. |
| Split panes and tabs share one read state per conversation. Any displayed duplicate reads for all of them. Hidden tabs and the unfocused pane of a collapsed split never read. Each displayed view draws its own line with view-scoped IDs (`chat/timeline.rs:22-27`) | Kept. Teams pop-out chats share read state with the main window. A per-pane state would show two different counts for one conversation. The pane scrolled up loses its jump control when another pane reads the tail, which is correct because the messages were seen. |
| The New line uses AccessKit `Splitter` | Kept under decision B until the owner answers question 3. |

## Questions for the owner

1. **Dropped batch on return.** Leaving within the one-second window drops the announcement. Should returning speak a one-time "N new messages" summary? *Recommendation: no.* Slack, Teams and Discord do not announce on opening a conversation, and the speech would queue behind the destination's focus announcement. Rely on defect 8's sidebar state and the jump control's name.
2. **Announcements while the window is unfocused.** Probe: with the window inactive, a Design arrival still announced "1 new message". Decision C stops reading but not speaking. In another app, that speech names neither Aulora nor the conversation, which is the same accuracy problem defect 3 fixed for other conversations. *Recommendation:* gate `live.arrivals.announce` on `live.active` (`chat/live/arrivals.rs:316`), cancel the batch on deactivation (`live_activation`, `chat/live/arrivals.rs:201-208`), and leave background arrivals to OS notifications. Some screen reader users like hearing activity in the background, so this is your call.
3. **VoiceOver says "splitter".** The AccessKit sources pinned in `Cargo.lock` show a narrow fix is available. Windows already reports a separator: `Role::Splitter` maps to `UIA_SeparatorControlTypeId` and ARIA role `separator` (`accesskit_windows` 0.34.0 `node.rs:193, 362`). macOS honours `role_description` as `AXRoleDescription` (`accesskit_macos` 0.26.3 `node.rs:489-495`) and keeps `AXSplitter` as the role. On Linux, any `role_description` turns the AT-SPI role into `Extended` (`accesskit_atspi_common` 0.19.1 `node.rs:88-90`), which would lose Separator. *Recommendation:* in `new_line` (`chat.rs:105-111`), set `role_description("separator")` under `#[cfg(target_os = "macos")]` only, localise it with the other strings, and confirm the result with VoiceOver on a Mac. No other role fits. `Heading` would put every unread change in heading navigation, `Group` reads as "group" around nothing, and `ListItem` would corrupt the list's set size and positions.

## Checks for this pass

On `e8ada992` with a clean tree:

- Five throwaway probes were appended to `chat/live/tests/read_state.rs` and run with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture`. All five ran and printed the states above: pinned return (count 20 → 0, rendered rows `row.2035`–`row.2043`), refocus after a burst (11 unread, jump moved from row 44 to row 24), sidebar and focus name, unfocused announcement, and a send during a storage delay. The file was then restored with `git checkout`, and `git status` was clean.
- `cargo test -p aulora-ui-gpui --locked read_state`: 8 passed.
- `python3 -B m0b/provenance.py --verify`: exit 0 for archived build `975142b7`. No qualifying pair, as recorded at `e8ada992`.
- No screenshots, control manifest, reader protocol or focus replay changed. No `/tmp` files were created.

## Resolution on 20 December 2026

The four defects above, the three owner questions and the council findings on `4247f905..c309c33b` are fixed. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/`. Tests are in `chat/live/tests/` unless noted.

### One reading rule

A message from someone else is read only once enough of its body has painted in a displayed view of a focused window. A view is displayed when it is not hidden and not the unfocused pane of a collapsed split. Enough means the visible part of the body is at least the smaller of its own height and half the viewport, or the body's bottom edge is inside the content mask.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| A1, every unwatched arrival | Fixed in `f3f0b387` | Every arrival from others gets a paint watch (`Reading::arrive`). The pinned rule's `unread.retain(needs_paint)` and the `unread.clear()` in `jump` are gone, so End, scrolling to the bottom and jumping never read unpainted rows. | `scrolling_to_the_bottom_reads_only_painted_rows` (End and wheel), `duplicate_views_share_read_position_until_the_last_leaves` now paints before it reads |
| A2, minimum visible share | Fixed in `f3f0b387` | `seen` in `chat/live.rs` applies the share rule inside the marker's paint callback. The M0b `visible` trace still logs any intersection. | `one_pixel_of_last_row_or_its_body_does_not_pin_or_mark_read` (renamed, adds the New line, author line and 1 px of body), `tall_row_with_only_its_first_line_visible_is_not_read` (also 1 px under half the viewport) |
| A3 and defect 5, return | Fixed in `f3f0b387` | When a displayed view returns to a conversation with unread messages and the New line starts above the viewport, `land_on` puts it at the top. A reader who left scrolled above the run keeps their place, and the control points down to it. | `returning_to_a_conversation_left_at_the_bottom_keeps_unseen_arrivals_unread`, `returning_with_unread_messages_draws_the_new_line_above_the_oldest` |
| A4 and defect 6, jump | Fixed in `f3f0b387` | The control targets the oldest unread row at or below the top of the view and puts it at the top, with the New line when it starts the run. Only rows that then paint are read. Pressing again continues down. Rows skipped above the view stay unread under the New line and the sidebar marker, and the control is not offered for them, so it never scrolls up under its down icon. Its accessible name is now "N new messages. Jump to new messages". While the window is unfocused, following stops before the first unseen arrival leaves the top (`Reading::hold`). An arrival above pending or failed messages is revealed the same way, which replaces the upward jump recorded on 18 December. The 01g visuals are unchanged. | `refocus_after_a_burst_lands_on_the_new_line`, `jump_goes_to_the_oldest_unread_row_and_reads_only_painted_rows`, `burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it`, `arrival_above_a_pending_backlog_is_revealed_and_read_when_painted` |
| A5, no panics in `jump` | Fixed in `f3f0b387` | `jump` returns early when there is no reading, row or view. | Covered by the jump tests |
| B, own-post watermark | Fixed in `f3f0b387` | `Reading::through` advances on the Ack of an own send and on every own row: an echo that is a duplicate or confirms a pending draft, a matching snapshot row and a post from another device. Arrivals at or below it are never counted, and counted ones are cleared when it advances. A local save advances it to the current head. This implements owner decision A. The echo of a retried message now also catches up, which supersedes the 18 December note that a retry does not. | `late_events_before_an_acknowledged_send_are_read`, `echo_matching_a_pending_draft_reads_everything_before_it`, `confirmation_moves_across_local_rows_without_changing_read_anchor` (row 25 is now read by the Ack at 26) |
| C, announcement timers | Fixed in `f3f0b387` | `Batch` carries a generation. A timer acts only while its generation is current, and cancelling or emptying a batch advances it. Dropping a GPUI `Task` already cancelled the timer, so the reported early or consumed batch did not reproduce. The test passes with or without the token, which now guards against that dependency. | `cancelled_batch_timer_never_speaks_for_a_later_batch` |
| D7 and defect 7, focus name | Fixed in `5ad98ddd` | The first unseen row's accessible name starts with "New messages. ". The separator stays for object navigation. The fixture's row 999 carries the prefix, so `fixtures/controls.txt`, `fixtures/focus.txt` and `fixtures/reader.md` changed and `56c54779` re-pins them. | `first_unseen_row_name_starts_with_new_messages`, manifest and keyboard replay |
| D8 and defect 8, sidebar | Fixed in `5ad98ddd` | While the live conversation has unread messages, its sidebar item is bold in the text colour and its name ends ", unread". | `sidebar_marks_the_live_conversation_unread_while_away` |
| E1, no summary on return | Kept, now tested in `f3f0b387` | Returning speaks nothing. | `returning_with_unread_messages_draws_the_new_line_above_the_oldest`, `returning_to_a_conversation_left_at_the_bottom_keeps_unseen_arrivals_unread` |
| E2, no announcements while unfocused | Fixed in `f3f0b387` | `incoming_row` announces only while the conversation is displayed and the window is focused. `live_activation` drops a pending batch when focus leaves. | `nothing_is_announced_while_the_window_is_unfocused` |
| E3, VoiceOver wording | Fixed in `5ad98ddd` | On macOS only, the New line has the role description "separator". Linux and Windows keep the plain role. It still needs a check with VoiceOver on a Mac. | `new_line_role_description_is_macos_only` asserts the property for the platform it runs on |
| F, retained-pair merge bypass | Fixed in `f1fd2e61` | See [retained-binding.md](../../rust/evidence/m0b/retained-binding.md#merge-and-backdating-bypass). | `RetainedPair` in `rust/m0b/test_attempts.py` |

The Xvfb diagnostic has no window manager to grant focus and models a reader watching the stream, so it counts as focused. Real windows still need OS focus.

Each new GPUI test fails when its fix is reverted, except the timer test as noted. The three new `RetainedPair` failure tests fail against the previous `provenance.py`.

### Evidence

`56c54779` re-pins the qualification inputs. `9c594d1a` refreshes `gpui.txt`: the manifest and popup counts are unchanged, the focus replay speaks the row 999 prefix, and 54 scripted live cases pass. The unread and divider captures changed only in a 99 × 15 px box at the bold sidebar item and were replaced. The other eight GPUI captures matched byte for byte. The 01g reference did not change, so its browser suite was not rerun.

### M0b series

**M0b has a qualifying pair on `9c594d1a`.** The plan was fixed before the first trial. Senders alternated until each direction had three attempts. A direction without a clean capture would have gone on to at most six. Before each start the operator waited up to 30 minutes for the load to fall to 6.5, and the gate alone decided admission. Mira trial 1 waited the full 30 minutes. Its build then waited about an hour on the shared Cargo cache lock, and the gate rejected it as `HostBusy` after 160 seconds at loads of 10.18–21.78. Theo 1–3 and Mira 2–3 then ran in a quiet window at admitted loads of 2.98–5.00. All five completed with no warning, contention or extra retry. Mira completed 2/3 with a median p95 of 99.793652 ms and retained trial 2 (98.689149 ms). Theo completed 3/3 with a median p95 of 100.504424 ms and retained trial 1 (100.504424 ms). Two earlier launches stopped before any trial ran: one during its first load wait, and one when Docker refused a fixed database port. Neither created an attempt. `06baed52` archives all six attempts, moves the pair into the top-level sender directories with its trees in the ledger, and moves the `5ebc6ec2` pair to `supplemental/5ebc6ec2`. Details are in the [series note](../../rust/evidence/m0b/reading-rule.md). These are local diagnostics on a shared WSL host, so Checkpoint B still needs reference hardware.

### Checks for the resolution

On `06baed52`, which differs from `9c594d1a` only under `rust/evidence/m0b`, these pass:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- `cargo test --workspace --all-targets --locked` with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 161 passed, 0 failed and 4 ignored. That includes the server's `private_stream` integration test and 92 `aulora-ui-gpui` tests with 3 ignored.
- `recovery.py` and `faults.py` against their own databases in that container.
- The M0b unit tests: 46, including the 4 new `RetainedPair` tests.
- `test_qualification`: 101.
- `qualification_inputs.py --verify`, at `5ad98ddd`.
- `baseline.py --verify`: D10 is still `0bd1208d`.
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift`, with no drift in 788 packages, and `cargo deny check licenses`.
- `bun run docs:check`.
- `python -B m0b/provenance.py --verify --strict` exits 0 both with and without `--require-retained`.

This resolution is a documentation-only commit, so it cannot record its own check. The local Mira diagnostic and `--strict --local-capture mira` at the resulting head are reported with the PR handoff.

# Design-refiner pass on the reading rule, 20 December 2026

Input: `f3f0b387` (painted-only reading rule) and `5ad98ddd` (first-unseen name, sidebar unread, macOS separator description), plus the follow-up adjustments in the 20 December resolution above. Reviewed at `92bdc27f`. The owner decisions A, B and C and answers E1–E3 are binding and are not reopened. Question 2 below asks only how decision A applies to sends that were queued offline. The reference points are 01g's read rules, the conventions of Slack, Teams, Discord and iMessage, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** An edit under `rust/crates` or `rust/m0b` makes the M0b evidence on `9c594d1a` stale. The defects below are recommendations for the next code round. Seven throwaway probes in a temporary `chat/live/tests/probe.rs` reproduced them. That file was then deleted and `chat/live/tests.rs` restored with `git checkout`. This pass does not re-report the two Codacy warnings that the next round fixes: `read_state.rs` has 596 NLOC and the test at `reading.rs:65` is 56 lines long.

Paths below are relative to `rust/crates/ui-gpui/src/`.

## Defects found and left for the next code round

| # | Severity | Where | What happens (probe) | Expected | Recommended fix and test |
|---|---|---|---|---|---|
| 9 | Medium | `chat/live/arrivals.rs:349-362` (`unread_below`), `:483-487` (`latest`) | The reader is scrolled up and 20 messages arrive. They press End or wheel to the bottom. Rows 25–35 were never painted, so they stay unread, which is correct under the painted-only rule. But the control is gone (`latest` is `None`), and nothing in the conversation says that 11 messages above are unread. The only cues are the New line, which is off screen, and the sidebar item, which still reads "design-review, call in progress, unread" while the conversation is open. After a partial wheel scroll the control said "2 new messages" while 12 were unread. The other 10 were above the view. The only way back is to leave and return, after which `land_on` puts the New line at the top (probe 3). | Every unread state needs a way out (heuristic 3, user control; heuristic 1, visibility of system status). Discord shows "N new messages since …" at the top, with Mark as read, and Esc marks the channel read. Slack's Esc does the same. A count that leaves rows out without saying so is honest about where the control goes but misleading about the total. | Owner question 1 chooses the affordance. Without new visuals: Esc in the timeline or composer marks the conversation read, as Slack and Discord do. That is an explicit user action, not an inference from painting, so the painted-only rule is unchanged. With an 01g amendment: when `unread_below` is empty but `unread` is not, show the same status control with an up icon and the name "N new messages. Jump to first new message". It targets `read.first` and uses the total count. Tests: `end_past_unread_rows_offers_a_way_back_to_them` and `escape_marks_the_conversation_read`. |
| 10 | Medium (accessibility) | `chat/live/arrivals.rs:502-505` (`latest` → `on_click`) | Shift+Tab from the composer, then Enter on "N new messages. Jump to new messages". The view puts the New line at the top, but focus goes back to the composer, so the screen reader says "Message #design-review" (probe 5). To read the new messages the user must find row 24 again by hand. The live unread pass kept "Enter returns focus to the composer" when the control went to the tail, where the composer is the natural next stop. `f3f0b387` changed its target to the oldest unread row partway up the list, so that reason no longer holds. | A control named "Jump to …" moves focus to its target, as skip links do (WCAG 2.4.3 Focus Order, and 2.4.6). The target row's name already starts with "New messages. ", so focusing it speaks exactly the cue the line gives sighted users. | When the control is activated from the keyboard, focus the target row (`views.timelines[&tab].rows[item_ix].focus`) instead of the composer. Arrow keys then read down the run, and Tab returns to the composer. A pointer click can keep composer focus. Test: `keyboard_jump_focuses_the_first_new_message`, extending the Shift+Tab and Enter steps of `burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it` to assert `gpui_focus` is `row.2024` with the prefixed name. This changes `fixtures/focus.txt` only if the replay covers the control. Today it does not. |
| 11 | Medium | `chat/live/arrivals.rs:328-338` (`follow_target`), `:314-326` (`follow`) | The window is unfocused. macOS and Windows both scroll inactive windows under the pointer. 20 arrivals hold row 24 at the top, and the reader then wheels to the end (top 44). The next arrival snaps the view back to row 24 (probe 2). The view is pinned at the end, so `follow` applies the hold target again. | Never undo the reader's own scroll (heuristic 3). The hold exists to keep the New line in view while nobody can read. Once the reader has scrolled past it, that choice wins. | In `follow`, apply the hold only to a view where the hold row is not `above` the top. A view the reader has scrolled past follows the end as usual. Test: `unfocused_scroll_past_the_hold_is_not_undone_by_the_next_arrival`, which unfocuses, sends a burst of 20, scrolls to the end, adds one arrival and asserts the top stays at the end. |
| 12 | Low | `chat/live.rs:297-302` (`seen`, second clause) | The reader is focused, and a 22 px body sits at the top edge with only its bottom 2 px inside the mask. It counts as read (probe 1). A 1 px sliver of a body's top edge at the bottom of the view does not, so the rule is lopsided. This clause only gives extra credit when the reader jumps past a message (End, Page Down, the jump control, landing). Continuous scrolling already meets the share rule on an earlier frame. Those jumps are exactly where a message can go unseen. | The share rule, min(body height, half the viewport), already reads a tall message that the reader scrolled through. A sliver at either edge is not evidence of reading. | Remove the bottom-edge clause, or require `shown >= share.min(px(t::COPY_LINE))` alongside it. Before relying on it, check that `final_row_taller_than_the_viewport_pins_at_its_bottom_edge` still passes. That test is about pinning, not reading, but it lives nearby. Test: `sliver_of_a_body_bottom_at_the_top_edge_is_not_read`. |
| 13 | Low | `chat/live/arrivals.rs:483-487` (`latest`), visible in `shots/gpui-m0b-divider.png` | In an unfocused window, or in the headless capture, three unread messages sit fully on screen under the New line. The control still reads "3 new messages" with a down chevron. Nothing is below it, and pressing it does not move the view. | Slack, Teams and Discord show a "new messages" pill only when unread messages are below the fold. The New line already marks rows the reader can see. | Offer the control only when some row from `unread_below` extends below the viewport's bottom edge. Keep the count text as it is. Test: `jump_control_is_not_offered_when_every_unread_row_is_on_screen`. The divider capture would lose the pill, so it is re-captured in the same round. |
| 14 | Low | `chat/live/arrivals.rs:251-254` (`land_on`), `:374-377` (`jump`) | Landing and jumping put the New line flush with the top of the viewport. The last message the reader saw is entirely off screen. | Slack and Teams leave the end of the previous message visible above the line, so the reader can confirm where they left off (heuristic 6, recognition). | Scroll to `item_ix - 1` with `offset_in_item` set to that row's height minus about one line (`s(6)`), clamped at zero. The row then starts just below the top. Tests: assert in the landing and jump tests that the New line's top is inside the viewport and below its top edge. |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| "Enough of the body": min(body height, half the viewport) | Kept. This rule is stricter than Slack and Teams, which mark a conversation read when it opens. The strictness comes from the owner's painted-only rule. A normal message must show its whole body, which takes one glance. A long paste needs half a viewport, so a reader in a short split pane can still read a 2,000 px message. There is no dwell time, and no mature chat client uses one. Only the bottom-edge clause is lax (defect 12). |
| Landing on the New line on return, while a reader who left scrolled above the run keeps their place | Kept. This is Slack's default "start me where I left off", and it matches Discord. The two cases agree: either way the reader returns to the oldest unseen message or above it, never past it. Probe 3 shows it is also today's only route back to skipped rows (defect 9). Defect 14 adds context above the line. |
| Down-only jump named "N new messages. Jump to new messages" | Kept. The name, icon and motion agree (WCAG 2.4.6), and the visible text starts the accessible name (WCAG 2.5.3). The count covers exactly the rows the control will move through. Rows above are covered by defect 9 and question 1. |
| Unfocused hold before the New line | Kept as a consequence of decision C. Nothing can be read without focus, and following would push the New line off the top. Someone watching a second monitor without focusing it sees following stop after a screenful of unseen messages. That is visible state, not lost state, and the first focused paint reads what is on screen. Defect 11 limits the hold to views the reader has not moved. |
| Sidebar ", unread" and bold weight: when they clear | Kept. The marker appears with the first unseen arrival, clears on the paint that reads the last unread row or on an own post, and stays after leaving, which is when it matters. While the conversation is open, the marker also shows on the selected item (probe 3). Slack, Teams and Discord never mark the open conversation unread, but today it is the only in-view cue for skipped rows. See question 3. |
| "New messages. " name prefix together with the separator | Kept, with no duplicate on the paths people use. Focus and arrow keys speak the row's name once, starting "New messages.". VoiceOver's VO-arrow and NVDA's object navigation move row by row, so they also hear the row name once. The separator child is reached only by interacting with the row (VO-Shift-Down) or with NVDA's object navigation into it. That level already repeats the author and body from the row name, so the repeat is consistent. Browse-mode linear reading does not apply: NVDA's virtual buffer and JAWS's virtual cursor are for web content, not native UIA trees. The VoiceOver check on a Mac recorded under E3 is still outstanding. |
| Own-post watermark, including the retried message's echo | Kept for online sends and for retries. "Try again" sits on the failed row at the tail, and the retry reveals the tail. In probe 7 the rows before it were already read before the echo arrived, so a retry is a deliberate send like any other under decision A. The exception is a message queued offline: see question 2. |
| Announcements | Unchanged and outside this scope. They follow E1 and E2. |

## Questions for the owner

1. **How does a reader reach unread rows skipped above the view (defect 9)?** *Recommendation:* add both. First, Esc marks the conversation read, as in Slack and Discord. It needs no new visuals and is an explicit act, so the painted-only rule still governs inference. Second, the upward variant of the status control, "N new messages" with an up icon, shown only when nothing unread is below. That needs a one-line 01g amendment for the icon. If you want no visual change, Esc alone resolves the dead end for keyboard users, but pointer users would still have to scroll.
2. **Decision A for a message queued offline.** Today the watermark advances to the server sequence of the own post, which is the Ack or echo (`chat/live/reconcile.rs:105`, `:142-143`). For a message composed offline and committed on reconnect, that marks read everything others posted during the outage. Probe 6: five rows the reader never painted went from unread to read on the echo, and the New line disappeared. `echo_matching_a_pending_draft_reads_everything_before_it` encodes this. *Recommendation:* for this device's drafts and retries, cap the advance at `head` when the local save happens (`chat/live/delivery.rs:122` already records it) and let painting read the rest. Posts from another device keep the full sequence, because this device has no better signal. In the online case nothing changes in practice, because sending reveals the tail and those late rows paint as they arrive. The test above would then assert that rows 25–29 stay unread under a New line above the reader's own message, which Slack and Teams also show after an outage.
3. **Should the sidebar mark the open conversation unread?** *Recommendation:* keep the marker until question 1's affordance lands. After that, show ", unread" and bold only while no displayed view shows the conversation (`navigation/directory.rs:47`, using `showing_any`), matching Slack, Teams and Discord.

## Checks for this pass

On `92bdc27f` with a clean tree:

- Seven throwaway probes in `chat/live/tests/probe.rs`, registered temporarily in `chat/live/tests.rs`, ran with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture --test-threads=1`. All seven passed and printed the following:
  1. A 2 px bottom sliver of a 22 px body was read.
  2. The hold took the top back from 44 to 24 after the reader scrolled.
  3. After End, 11 rows were unread, the control was absent, and the sidebar showed ", unread" while Design was open. Returning landed on the line at 24.
  4. With 12 unread, the control said "2 new messages".
  5. After a keyboard jump, focus was on `composer`.
  6. The echo cleared five unpainted rows and the line.
  7. Rows before the retry were already read before its echo arrived.
- The probe file was deleted and `chat/live/tests.rs` restored with `git checkout`. `git status` was then clean.
- `cargo test -p aulora-ui-gpui --locked read_state`: 20 passed.
- `python3 -B m0b/provenance.py --verify`: exit 0 for archived build `9c594d1a`.
- `gpui-m0b-unread.png` and `gpui-m0b-divider.png` were inspected for defect 13. No screenshot, fixture, manifest or focus replay changed, and no files were created in `/tmp`.

## Resolution of the reading-rule pass, 20 December 2026

All six defects, the three owner decisions and the two Codacy warnings above are resolved. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/` or `mockups/`. Tests are in `chat/live/tests/` unless noted.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| 9 and decision 1, skipped unread rows | Fixed in `e2e2a8f2` | Esc in the composer or a message of a displayed Design view marks the conversation read and clears the New line (`Shell::escape_marks_read` in `chat/live/jump.rs`, wired in `commands/keys.rs`). Esc passes through when there is nothing to clear, and does nothing elsewhere. When unread rows exist only above the view, the jump control points up with the new `i-up` chevron, is named "N new messages. Jump to earlier new messages", counts those rows and goes to the oldest with a line of context. The jump control moved from `arrivals.rs` to `jump.rs`. | `read_state/jump.rs`: `escape_marks_the_conversation_read`, `end_past_unread_rows_offers_a_way_back_to_them` (replaces `scrolling_to_the_bottom_reads_only_painted_rows`), `live_jump_control_matches_the_manifest_and_focus_replay` |
| 10, keyboard jump focus | Fixed in `e2e2a8f2` | Keyboard activation focuses the target row, whose name starts "New messages. " when it begins the run. A pointer click keeps composer focus (`Shell::activate_latest`). | `reading.rs`: `burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it` now asserts focus on `row.2024` with the prefix. `read_state/jump.rs`: `pointer_jump_keeps_focus_in_the_composer_and_keyboard_jump_moves_it` |
| 11, unfocused hold | Fixed in `e2e2a8f2` | `follow` applies the hold only to a view whose held row does not start above the top. Revealing an arrival above a pending backlog is unchanged. | `read_state/window_focus.rs`: `unfocused_scroll_past_the_hold_is_not_undone_by_the_next_arrival` |
| 12, share rule | Fixed in `e2e2a8f2` | `seen` (`chat/live.rs`) drops the bottom-edge clause. A body is read when its visible height is at least min(body height, half the viewport), at either edge. A tall message is read once it fills half the viewport, and `final_row_taller_than_the_viewport_pins_at_its_bottom_edge` still passes. | `read_state/share.rs`: `share_rule_is_the_same_at_both_edges` (2 px at the top edge and 1 px at the bottom edge are not read), `sliver_of_a_body_bottom_at_the_top_edge_is_not_read`, `one_pixel_of_a_body_top_at_the_bottom_edge_is_not_read` |
| 13, down control on screen | Fixed in `e2e2a8f2` | The down control appears only while an unread row reaches below the viewport. The count text is unchanged. | `read_state/jump.rs`: `jump_control_is_not_offered_when_every_unread_row_is_on_screen`. The divider capture was retaken, see below. |
| 14, context above the New line | Fixed in `e2e2a8f2` | Landing, jumping, the unfocused hold and the backlog reveal put the previous row's last 24 px (`s(6)`) above the target row. With the previous row unmeasured, the target starts at the top. | `Rig::lands_with_context` in the landing, jump, refocus, burst and backlog tests |
| Decision 2, own-post watermark | Implemented in `e2e2a8f2` | This device's drafts and retries read only what the device had at the local save (`delivery.rs`). Acks and echoes of local operations no longer advance the watermark (`reconcile.rs`). A post from another device, as an event or a snapshot row, still reads everything before it. | `read_state/own_posts.rs`: `offline_queued_post_leaves_arrivals_from_the_outage_unread`, `echo_matching_a_pending_draft_reads_only_what_the_save_saw` (was `echo_matching_a_pending_draft_reads_everything_before_it`), `late_events_before_an_acknowledged_send_stay_unread_until_painted` (was `late_events_before_an_acknowledged_send_are_read`). `continuity.rs`: `confirmation_moves_across_local_rows_without_changing_read_anchor` now keeps row 25 unread. |
| Decision 3, sidebar marker | Implemented in `e2e2a8f2` | ", unread" and the bold weight show only while no open, non-collapsed view displays the conversation (`Shell::live_unread`). | `read_state/semantics.rs`: `sidebar_marks_the_conversation_unread_only_while_no_view_displays_it` |
| 01g amendment for decision 1 | Made in `0c6ab16a` | `mockups/rust-app/01g-ember-loam.html` gains `i-up`, which is `i-down` mirrored about its centre line, with a comment. Nothing in the reference draws it, and nothing else changed. GPUI's `assets/up.svg` uses the same path and stroke. The asset digest in `rust/licenses/inventory.toml` and `rust/evidence/m0a/licenses.txt` were updated in `e2e2a8f2`. | Three `Jump up` checks in `mockups/rust-app/tests/layout.mjs`. `a4a74c66` replaces a constructed `RegExp` in them that Codacy flagged. |
| Codacy, `read_state.rs` 596 NLOC | Fixed in `e2e2a8f2` | `read_state.rs` keeps the shared helpers (153 NLOC). Its tests moved to seven topic modules under `read_state/`: announcements, jump, own posts, returning, semantics, share and window focus. The largest is 184 NLOC. | Same tests, moved |
| Codacy, `reading.rs:65` 56 lines | Fixed in `e2e2a8f2` | `burst_above_history` and `jump_through` hold the setup and the jump loop. The test is 18 NLOC and keeps every assertion. | As above |

At GPUI's end-of-list anchor, rows have no bounds and the logical top is the row count. Items 11 and 13 and the upward control therefore needed a real `above` test there. `Timeline::above` compares where a row starts with the end scroll offset, from measured heights, and restores the anchor, which the next layout settles as before. A row with no measured height counts as skipped when measured rows follow it, and as new when none do. Nothing reaches below at the end anchor.

The control manifest gains `[liveJumpDown]` and `[liveJumpUp]`, checked against the scripted live tree. `fixtures/focus.txt` gains a live replay after a blank line, and `keyboard_sequence` compares only the part before it. `fixtures/reader.md` gains a "Live jump control" section. `e1c3b75e` re-pins the qualification inputs.

Each new or changed test was checked against its fix. With each fix reverted in turn (items 10 to 14, Esc, the upward control, the watermark and the sidebar), the named tests fail, and they pass with it.

### Evidence

`3d09f18e` refreshes `gpui.txt`. The manifest, tab-stop and popup counts are unchanged, and 64 scripted live cases pass (54 before). Eight of the ten GPUI captures match byte for byte. `gpui-m0b-unread.png` changed only in the 99 × 15 px sidebar item, which is no longer bold while Design is displayed. The old divider capture scrolled to row 20, which clipped the last unread body by a few pixels, so the down control was correctly still offered. `5c2ed272` scrolls the capture to the end, so all three arrivals show under the New line without a jump control. The 01g browser suite passes 553 of 553: the previous 550 checks and the three new ones. It was run again after `a4a74c66`.

### M0b series

**Deferred to the end of PR #146.** The owner decided to record M0b once, after the next refiner pass lands, to save build time and host load. No attempt ran on these builds. A registered operator script for `a4a74c66` was stopped while it waited for its 23:00 start, before its first trial. `current.txt`, `inputs.txt` and the retained pair stay on `9c594d1a`, and `rust/evidence/m0b/README.md` records the deferral (`2691a044`). Strict provenance therefore reports stale M0b inputs.

### Checks for the resolution

One consolidated pass ran at `2691a044`, one step after another, reusing the existing build. That commit differs from the code-final `5c2ed272` only in evidence, screenshots, the mockup test and documentation. These pass:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- A single `cargo test --workspace --all-targets --locked` with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 171 passed, 0 failed and 4 ignored. That includes `private_stream` and 64 scripted live Design cases. The two ignored screenshot tests passed separately before the captures were replaced.
- `recovery.py` and `faults.py` against their own databases in that container.
- The M0b unit tests (46), `test_qualification` (101), `qualification_inputs.py --verify` (inputs commit `0c6ab16a`) and `baseline.py --verify` (D10 is still `0bd1208d`).
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift` (788 packages, 69 asset files, no drift), `cargo deny check licenses` and the license digest binding.
- Lizard 1.26.1 with Codacy's settings finds no function over 50 NLOC, no function with more than 8 parameters and no file over 500 NLOC. Codacy reports no new issues at `a4a74c66`.
- `bun run docs:check`.

`python -B m0b/provenance.py --verify --strict --local-capture mira` exits 2 with "stale M0b input trees", both with and without `--require-retained`. This is expected while the M0b series is deferred.

`test_qualification` fails five of its Cargo shim tests when `TMPDIR` points inside the Cargo workspace. That was reproduced, and it passes with the default `TMPDIR`. This resolution is a documentation-only commit, so it cannot record its own check.

# Design-refiner pass on the jump control and Esc, 21 December 2026

Input: `e2e2a8f2` (defects 9–14 and owner decisions 1–3) and `0c6ab16a` (the 01g `i-up` amendment), reviewed at `93d49ce2`. Owner decisions 1, 2 and 3 are binding and are not reopened. Esc marks the conversation read, the jump control has an upward variant, the watermark stops at the local save, and the sidebar marks the conversation only while no view displays it. This pass asks whether each decision works the way people use it, including keyboard, screen reader and switch or voice users. The reference points are 01g, the conventions of Slack, Teams, Discord and iMessage, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** The M0b series is deferred to the end of PR #146, so the defects below are recommendations for the code round that comes before that recording. Six throwaway probes in a temporary `chat/live/tests/read_state/probe.rs` reproduced the findings marked "probe". That file was deleted and `chat/live/tests/read_state.rs` restored with `git checkout`.

Paths below are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/`, `mockups/` or `gpui-0.3.0/`. The last of these is the GPUI crate pinned in `rust/Cargo.lock`.

## Defects found and left for the next code round

| # | Severity | Where | What happens | Expected | Recommended fix and test |
|---|---|---|---|---|---|
| 15 | Medium (accessibility) | `chat/live/jump.rs:159-160` (`latest` returns `None`), `lib.rs:95` (`control` → `.focusable()` with no tracked handle), `chat/channel.rs:246` | A keyboard user presses Shift+Tab to the jump control. Then the control goes away under their focus. Probe: the user posted from their phone, every unread row became read, and the control unmounted. The a11y tree's `gpui_focus` became `null`. A following Tab also left focus `null`, so the user could not move until they clicked. Anything that empties `jump_rows` while the control has focus does the same: another pane painting the rows, a snapshot prune, and Esc once defect 19 is fixed. The upward variant makes this more likely, because it stays on screen while the reader waits. | Removing the focused element must not drop focus (WCAG 2.4.3 Focus Order, 2.1.1 Keyboard). Fluent 2 and Apple HIG both move focus to the next logical element when a control disappears. Here that is the composer, which is the control's Tab successor. | Give `Timeline` a `latest: FocusHandle` and `.track_focus` it on the control. In `live_frame` (`chat/live/arrivals.rs:203-212`), when that handle is focused and `jump_rows(tab)` is `None`, focus `self.editor(tab)`. Test `focus_moves_to_the_composer_when_the_jump_control_disappears`: `skipped_above("End")`, press Shift+Tab, insert `row(45, "mira", …)`, paint, then assert `rig.focused().0 == "composer"` and that Tab moves on from there. |
| 16 | Medium (accessibility) | `chat/live/jump.rs:179-181` (`on_click` → `e.is_keyboard()`), `gpui-0.3.0/src/window.rs:8089-8108` | Assistive-technology activation takes the pointer path. If no listener is registered, GPUI handles an AccessKit `Click` by synthesizing a left mouse down and up at the node's centre, so `ClickEvent::is_keyboard()` is false. VoiceOver's VO-Space (AXPress), Narrator's Invoke, Voice Control and Switch Control, and Orca's DoAction therefore scroll the view and put focus back in the composer. On macOS, defect 10 is back for exactly the users it was fixed for. NVDA, JAWS and Orca pass Enter through as a key, so they get the keyboard path. Verified by reading the GPUI source. Probe 1 could not send an AccessKit action, because GPUI 0.3.0's test context has no public way to do that (`handle_a11y_action` is `pub(crate)`). | Every input path that serves a non-pointer user must land them where keyboard users land (WCAG 2.1.1, 2.4.3; Apple HIG accessibility, "actions behave the same for every input"). | Register `.on_a11y_action(accesskit::Action::Click, …)` on the control. It should call `activate_latest(tab, true, w, cx)`. A matched listener stops the mouse fallback (`gpui-0.3.0/src/window.rs:8072-8086`), and `layout.rs:102` already uses this pattern. Test: move the handler body into a function and assert that it focuses `row.2024` with the "New messages. " prefix. Then add a VoiceOver VO-Space step to the "Live jump control" section of `fixtures/reader.md`, so the Mac check recorded under E3 also covers it. |
| 17 | Low | `chat/live/jump.rs:63-77` (`show_with_context`), `chat/live/arrivals.rs:254-265` (`land_on`) | The line of context is computed from heights that the next layout replaces. Probe 5 started with a 1100 px wide window and measured the New line row's top below the viewport top. The landing tests require 1–24 px. Results: returning after the window was narrowed to 760 px while in General gave 112 px, and widening to 1440 px gave 46 px. A jump after a width change while in Design gave 202 px (narrower) and 136 px (wider). A width change marks every row unmeasured (`gpui-0.3.0/src/elements/list.rs:1551-1560`). Then `height` in `show_with_context` is 0 or a height from the old width. With 0, the anchor goes to the previous row's top, so the target lands a whole previous message lower. The doc comment's fallback, "starts at the top instead", is never reached. For a long paste in a short split pane, the New line can fall below the fold, and keyboard focus lands on a row off screen. The same would happen for any row that grows after layout, such as image loads once live rows carry attachments. Opening and closing the sidebar or the split changes the width, so this is not rare. | Landing is always the same: the New line near the top, with one line of context. | (a) If `height <= px(0.)`, scroll to `ListOffset { item_ix: index, offset_in_item: px(0.) }`, as the comment says. (b) Store the index as a pending context request on `Timeline`. At the start of the next `live_frame`, while `logical_scroll_top()` is still what was set, apply `show_with_context` again so it uses heights measured at the current width. Test `context_line_survives_a_width_change`: run probe 5's two scenarios (resize while away and then return; resize while scrolled up and then jump) at 760 px and 1440 px, and assert `lands_with_context(24)` after one extra paint. |
| 18 | Low | `chat/live/jump.rs:76` (`s(6)`), `chat.rs:346` (`py_3`, 12 px), `rust/crates/tokens/src/lib.rs:68` (`COPY_LINE` 22 px) | Defect 14 asked for "the end of the previous message". The 24 px of context includes the previous row's 12 px bottom padding, so only the lower 12 px of its 22 px last line shows. That is the bottom of the x-height and the descenders. A reader cannot tell what the message said, so it does not do its job of confirming where they left off. This was computed from the layout values and not captured. No current screenshot shows a landed jump. | Slack and Teams show one legible line of the previous message above the New messages divider. | Use the row's bottom padding plus one copy line: `px(12.) + px(t::COPY_LINE)`, which is 34 px. Name the padding as a token next to `py_3`, so the two values cannot drift apart. Change `Rig::lands_with_context` to accept `COPY_LINE < gap <= 12 + COPY_LINE`. Add a capture of a landed jump to the next GPUI evidence refresh. |
| 19 | Low | `chat/live/jump.rs:147-151` (`escape_marks_read`, `inside`) | Esc while the jump control has focus does nothing. Probe 2: after Shift+Tab to "11 new messages. Jump to earlier new messages" and Esc, 11 rows were still unread, focus and the label were unchanged, and the key went on to other handlers. The control is the one element that is about unread messages, so it is where a reader most expects Esc to apply. `fixtures/reader.md` documents only the composer and messages. | Esc should apply in every element that belongs to the conversation (heuristic 4). Discord's Esc works anywhere in the channel view. | Count the control in `inside`, using the handle from defect 15, and land focus in the composer afterwards (defect 15 does this). Update `fixtures/reader.md`. Test: extend `escape_marks_the_conversation_read` with Shift+Tab, Esc, then assert no unread rows and focus on `composer`. |
| 20 | Low (performance) | `chat/live/reconcile.rs:140-143` (`apply_row`, `local`) | Decision 2's `local` test scans every entry for each applied row. `reset_live` applies every snapshot row, so a reconnect costs O(n²) string comparisons on the UI thread. Today's histories are small. The name is also loose: the test matches any known row with the same author and ID, not only this device's operations. | Applying a reconnect snapshot should scale linearly. | Keep a `HashSet<String>` of operation IDs this device saved (insert in `saved`, `chat/live/delivery.rs:106`, and in `move_retry`). Test `local` against that set. Rename it `ours_from_this_device`. Existing tests `offline_queued_post_leaves_arrivals_from_the_outage_unread` and `echo_matching_a_pending_draft_reads_only_what_the_save_saw` cover the behaviour. |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| Esc precedence and conflicts | Kept. The order in the code already puts the innermost user intent first. The open popup handles Esc (`commands/keys.rs:92`, `overlay.rs:349`). An IME composition returns before any shell handling (`commands/keys.rs:171-180`). The directory overlay closes next (`:191`). Only after those does Esc mark the conversation read (`:195`), and only with focus in a displayed Design composer or message. Search, the find field and the filters are not inside that check, so their Esc is unaffected. Message rows handle only Up and Down (`chat.rs:403-415`), and splits handle no Esc. No current Esc use conflicts. When message editing, replies or in-conversation search arrive, their Esc must be handled before this one. Slack cancels an edit before it marks a channel read. |
| No confirmation for Esc | Kept. Slack and Discord mark the conversation read on Esc without asking, and the action is frequent and low-stakes. A confirmation on a routine key teaches people to dismiss dialogs without reading (heuristic 5 favours prevention over confirmation). The cost of an accidental Esc is losing the New line, which is recoverable in principle. See question 3 for reversibility. |
| Up and down are never both offered. Down wins | Kept within today's model. `jump_rows` returns the upward variant only when nothing unread lies at or below the top (`chat/live/jump.rs:99-107`), so the icon, name and motion always agree. Probe 4 shows the cost: 7 unread rows above and 11 below give "11 new messages. Jump to new messages" while 18 are unread. Once the reader has gone through the 11, the control turns up and counts 7. Question 1 proposes a simpler model. |
| Upward wording, "N new messages. Jump to earlier new messages" | Kept. "Earlier" is temporal, not spatial, which is right for a screen reader user who has no picture of up and down. The visible text starts the name (WCAG 2.5.3). The name differs from the downward variant, so a user who meets both can tell them apart. |
| `i-up` symbol (`mockups/rust-app/01g-ember-loam.html:3230`, `assets/up.svg`) | Kept. It is `i-down` mirrored about y = 12, with the same 1.7 stroke and round caps and joins. Using a chevron instead of an arrow matches the downward variant and the rest of 01g's direction glyphs. Slack's arrow would be the only arrow in the set. |
| Pointer jump keeps composer focus. Keyboard jump focuses the row | Kept. A pointer user sees where they landed, and Slack's and Teams' new-messages pill does not take focus from the composer. A keyboard user needs focus at the target to read from there. The split is correct. Defect 16 is only about which path assistive-technology activation takes. |
| End-anchor `above()` under window resizes | Kept for now. Probe 3 resized four times at the end anchor (700 × 900, 1440 × 900, 1440 × 480, 560 × 900). The upward control, its count of 11 and the anchor stayed consistent on the first frame and after settling. It is still fragile in two ways: `above` moves the list's scroll anchor three times and restores it inside render (`chat/live/jump.rs:30-42`), and it relies on GPUI's internal summary heights. Simplification S2 below replaces it. |
| Decision 3 with several panes | Kept. `ui-gpui` opens one OS window, so "multiple windows" means tabs and panes. A Design view in a non-collapsed pane counts as displayed even while another pane has focus. That is right, because its rows paint and are read where the reader can see them. The unfocused pane of a collapsed split, a background tab and a detached view do not count, so the sidebar marks the conversation in those states. A displayed view in an unfocused OS window also hides the marker. On refocus the reader sees the held New line in the view itself, so the marker would repeat what is already on screen. |
| Decision 2 watermark | Kept. Probes in the 20 December pass and the regression tests cover online sends, offline queues and retries. Defect 20 is about cost and naming only. |

## Is the live-reading model coherent?

The core is coherent. One inference rule decides what has been read: enough of the body painted in a displayed view of a focused window. Two explicit acts override it: posting, and Esc. Everything that has been read follows from those three, and every case the probes tried in the last three passes is explained by them.

The navigation layer has grown special cases. It now has a downward and an upward variant with different counts, an end-anchor geometry path with its own rules for unmeasured rows, and four callers of `show_with_context` (landing, jump, hold, backlog reveal), each with its own preconditions. Defects 15, 17 and 19 all sit in that layer. Three simplifications would reduce it without changing the reading rule:

- **S1, one count and one target.** The control always shows the total unread count and targets the oldest unread row. Its chevron points to where that row is. This removes the "count only what the control moves through" rule and the case where 11 are shown while 18 are unread. The number next to the control would always match what Esc clears, which is the same number the sidebar would show when away. See question 1.
- **S2, above and below from paint evidence.** The paint callback in `seen` (`chat/live.rs:300-304`) already sees every message body against the content mask each frame. Record the first and last painted row per view there, then define "above" as before the first painted row and "below" as after the last. That replaces `Timeline::above`'s scroll arithmetic and the end-anchor special case. It also uses the same source of truth as the read rule, and it does not depend on heights that change.
- **S3, one landing primitive.** Make landing, jumping, holding and the backlog reveal all request "land on row i" through a single deferred `Timeline` request, applied after layout. Defect 17's fix is that primitive, and it gives the four callers one tested path.

## Questions for the owner

1. **Should the control use one count and one target (S1)?** *Recommendation: yes.* Since decision 1, Esc clears every unread row, so a control that says "11" while Esc clears 18 is inconsistent (heuristic 4). Discord's top bar shows the total and goes to the oldest. This does not change 01g's visuals: the control keeps the same pill and graphite count, and the chevron still follows the target. The names would become "N new messages. Jump to new messages" (down) and "… Jump to earlier new messages" (up), with N as the total. The `liveJumpDown` and `liveJumpUp` manifest entries keep their wording.
2. **Should Esc give feedback and be discoverable?** Today Esc is silent (`fixtures/reader.md:152`), and nothing in the interface mentions it. A screen reader user hears nothing when it works and nothing when it does not apply. *Recommendation:* (a) when Esc clears something, speak "Marked as read" once in the existing polite `live-arrivals` region. That is a status message about a change the user cannot see (WCAG 4.1.3), and it adds no pixels. (b) Give the jump control an AccessKit description, "Escape marks all as read", which screen readers offer as a hint after the name. No visual hint or tooltip is needed, because 01g has no tooltip style for the status row and Slack and Discord teach this in their shortcut lists.
3. **How can an accidental Esc be reversed?** Esc cannot be undone, and there is no "Mark unread". *Recommendation:* no confirmation and no undo toast. Add "Mark unread" on a message later, where Slack, Discord and Teams put it: Alt+click, and a row action reachable from the keyboard. It would set the New line and the count from that row. It needs new 01g affordances, so it belongs after M0b, not in this PR.

## Checks for this pass

On `93d49ce2` with a clean tree:

- Six throwaway probes in `chat/live/tests/read_state/probe.rs`, registered temporarily in `chat/live/tests/read_state.rs`, ran with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture --test-threads=1` (probes 1–4 in one run, then probes 1, 5 and 6 one at a time). They printed the following:
  1. The AccessKit tree lists the control with `Click` and `Focus` actions but no bounds, so a synthesized activation could not be aimed. Defect 16 rests on reading `gpui-0.3.0/src/window.rs:8069-8108`.
  2. Esc with focus on the control left 11 rows unread and the control unchanged.
  3. After four resizes at the end anchor, the upward control and its count of 11 were consistent on the first frame and after settling.
  4. With 7 unread rows above and 11 below, the control said "11 new messages. Jump to new messages".
  5. The New line row's top gap was 112 px and 46 px on return after a width change, and 202 px and 136 px after a jump. The landing tests require at most 24 px.
  6. An own post from another device removed the focused control, `gpui_focus` became `null`, and Tab did not recover it.
- The probe file was deleted and `chat/live/tests/read_state.rs` restored with `git checkout`. `git status` was then clean.
- `gpui-m0b-unread.png` and `gpui-m0b-divider.png` were inspected. Neither shows a landed jump, so defect 18 is computed from layout values.
- The full workspace suite was not run, and neither was `m0b/provenance.py`. No Rust file changed, and the M0b series is deferred. No files were created in `/tmp`.

## Resolution of the jump-control pass, 21 December 2026

Defects 15–20 and the five owner decisions are resolved. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/` or `mockups/`. Tests are in `chat/live/tests/read_state/jump.rs` unless noted. Defect 20 landed in `d95d1748`, and everything else in `48a765c8`.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| 15, focus lost with the control | Fixed | `Timeline` has a `latest` focus handle (`chat/timeline.rs:11`), which the control tracks (`chat/live/jump.rs:265`). At the start of each frame, `live_frame` (`chat/live/arrivals.rs:210`) calls `keep_focus_off_a_missing_control` (`jump.rs:212`). If that handle has focus and no control is offered, focus moves to the composer. | `focus_moves_to_the_composer_when_the_jump_control_disappears`: Shift+Tab to the control, then a post from another device reads every row. Focus is on `composer`, and Tab reaches "Add to message". |
| 16, assistive-technology activation | Fixed | The control registers `on_a11y_action(Click)` (`jump.rs:281`), which calls `assistive_activation` (`jump.rs:200`) and so `activate_latest(tab, true, …)`. A matched listener stops GPUI's synthesized mouse click. `fixtures/reader.md` gains a VoiceOver VO-Space step, which also covers Narrator's Invoke, Voice Control and Switch Control. | `assistive_technology_activation_lands_where_the_keyboard_does`: the target row `row.2024` gets focus, with the "New messages. " prefix, and lands with context. GPUI 0.3.0 has no public way to send an AccessKit action, so the test calls the handler's function. |
| 17, context after a width change | Fixed | `show_with_context` (`jump.rs:103`) starts the row at the top when the previous row has no height. `Timeline::land` (`jump.rs:92`) records the request. `live_frame` marks it laid out (`lay_out_landing`, `jump.rs:130`) and requests a frame. In the next frame, `settle_landing` (`jump.rs:118`) applies it again with the heights measured at the current width, unless the view has moved since. | `context_line_survives_a_width_change`: returning after a resize while away, and jumping after a resize while scrolled up, at 760 px and 1440 px. The jump asserts the top-of-row fallback (row 24 at offset 0) before layout, then `lands_with_context(24)`. Reverting the re-application or the fallback fails the test. |
| 18, a whole line of context | Fixed | The context is `ROW_PADDING + COPY_LINE`, 34 px (`jump.rs:34`). `ROW_PADDING` (`chat.rs:21`) names the message row's 12 px padding, and the row now uses it (`chat.rs:350`). | `Rig::lands_with_context` (`read_state.rs:68`) now requires 34 px ≤ gap < 56 px. That is the whole last line and its padding, but not a second line. The audit's suggested range, 22 px < gap ≤ 34 px, still accepted the old 24 px, so the lower bound is stricter. `burst_keeps_anchor_and_focus_until_keyboard_jumps_through_it` (`reading.rs`) now expects 102 px instead of 112 px. The new `gpui-m0b-jump.png` capture shows a landed jump. |
| 19, Esc on the control | Fixed | `escape_marks_read` (`jump.rs:230`) counts the focused control as part of the conversation. After marking the conversation read, it moves focus to the composer. `fixtures/reader.md` documents Esc on the control. | `escape_marks_the_conversation_read` now also presses Shift+Tab and then Esc on the control. It then asserts that no rows are unread, that no control is offered and that focus is on `composer`. |
| 20, quadratic `local` scan | Fixed in `d95d1748` | `Connection::ours_from_this_device` (`chat/live.rs:23`) is a `HashSet` of operation IDs. IDs are added at a local save (`chat/live/delivery.rs:123`), at a manual retry (`delivery.rs:151`) and for any own uncommitted row, which includes drafts the journal restores (`chat/live/reconcile.rs:142`). `apply_row` looks the ID up in the set (`reconcile.rs:144`), and `clear_live` empties it. | The existing `read_state/own_posts.rs` tests. Three of them fail when the set is ignored. |
| Decision 1, S1: one count and one target | Implemented | `Shell::jump_target` (`jump.rs:145`) counts every unread row, which is exactly what Esc clears. It targets the oldest unread row. The control points up when that row starts above the view. Otherwise it points down while the newest unread row reaches below the view. The names, the 01g visuals and the manifest wording are unchanged. In every earlier test, the count was already the total. | `control_counts_every_unread_row_and_points_to_the_oldest`: after scrolling from row 3 to row 32 past 20 arrivals, the rows skipped above and the rows below are unread. The control shows their total and points up. It lands on row 24, then points down with the remaining total, which Esc clears. |
| Decision 2, Esc feedback | Implemented | Every Esc that clears something cancels any pending arrival batch and puts "Marked as read" in the polite `live-arrivals` region (`Batch::marked_read`, `arrivals.rs:164`). A later arrival clears the message (`arrivals.rs:414`), so the next Esc is spoken again. The control's AccessKit description is "Escape marks all as read" (`jump.rs:266`). Nothing visible changed. The manifest gains an optional sixth column, the description, which is checked where given (`src/tests/manifest.rs`). | `escape_says_marked_as_read_once_and_the_control_hints_at_it`, `escape_marks_the_conversation_read`, and the `liveJumpDown` and `liveJumpUp` manifest entries |
| Decision 3, no confirmation and no undo | Kept | Esc stays immediate and cannot be undone. See the later item below. | — |
| Decision 4, S3: one landing step | Implemented | Returning (`land_on`, `arrivals.rs:276`), jumping (`jump`), the unfocused hold and the backlog reveal (`follow`, `arrivals.rs:345`) all call `Timeline::land`. `Timeline::start_of` (`jump.rs:47`) replaces the two copies of the anchor-measuring closure in `above` and `show_with_context`. | Every `lands_with_context` test, plus `context_line_survives_a_width_change` |
| Decision 5, S2: above and below from paint evidence | Not adopted. The end-anchor fallback is kept. | See below. | — |

### Why S2 was not adopted

Defect 17 shows how fragile `Timeline::above`'s end-anchor arithmetic is. Even so, paint evidence cannot replace it safely in this code:

- **It is a frame late where answers are needed now.** Paint callbacks report the previous frame. `jump_target` decides the control's chevron, name and existence in the same render that follows a scroll or a landing. With paint evidence, the first frame after End or a jump would show the direction from before it. The read rule tolerates that lag, because rows read on one frame update on the next poll. The control would need an extra notify each time the painted range changes, which adds a frame of churn rather than removing a special case.
- **The decisions that use the end-anchor branch run before the first paint.** `land_on` decides whether to land when a view returns, in the frame before any of its rows paint. Until then its only evidence is from before it left. `follow` applies the hold to every pinned view, including hidden tabs and the unfocused pane of a collapsed split, which do not paint at all. Their evidence would be stale exactly where the end-anchor branch is used today.
- **Not every row has a paint callback.** `visible_marker` (`chat/live.rs`) exists only for watched rows, and outside measurement builds that means only unread ones. Recording the first and last painted row for each view would need a paint hook on every message row.

`above` therefore keeps its scroll arithmetic and its end-anchor fallback for rows with no measured height. S1 reduced its callers to one check of the oldest unread row, and S3 shares its measuring helper with landing. This is a design analysis, and no prototype was built. Probe 3 of this pass found the end-anchor answers consistent across four resizes, and `end_past_unread_rows_offers_a_way_back_to_them` keeps that path covered.

### Later item

- **Mark unread on a message.** This is the undo for an accidental Esc, placed where Slack, Discord and Teams put it: Alt+click, and a row action reachable from the keyboard. It sets the New line and the count from that row. It needs new 01g affordances, so it comes after M0b and is not in PR #146. *Done 23 December 2026: see [Mark unread on a message](#mark-unread-on-a-message-23-december-2026).*

Each new or changed test was checked against its fix. With each fix reverted in turn, the named tests fail: the focus move, the accessibility Click path, the re-application, the top-of-row fallback, the 34 px context, Esc on the control, the spoken confirmation and its reset, the S1 direction and the operation-ID set. They all pass with the fixes in place.

### Evidence

`0cd3f234` re-pins the qualification inputs at `48a765c8`, for `controls.txt`, `reader.md` and `chat.rs`. `b23a02a4` refreshes `gpui.txt` for build and inputs `48a765c8`. The workspace manifest, tab-stop and popup counts are unchanged. The two live manifest entries now also check the description. 69 scripted live Design cases pass, up from 64. All three offline captures and all seven live captures match the checked-in PNGs byte for byte. `mockups/rust-app/shots/gpui-m0b-jump.png` is new. After 20 arrivals while scrolled up, it shows the New line below the whole last line of the previous message ("hike."), with the control still counting 20, because the headless window is unfocused. The 01g reference did not change, so its browser suite was not rerun.

### Checks for the resolution

One consolidated pass ran at `b23a02a4`, one step after another, reusing the existing build. That commit differs from the code-final `48a765c8` only in the inputs pin, `gpui.txt` and the new capture. These pass:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- A single `cargo test --workspace --all-targets --locked`, with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 176 passed, 0 failed and 5 ignored. That includes `private_stream` and 69 scripted live Design cases. The three ignored screenshot tests passed separately, before the evidence refresh.
- `recovery.py` and `faults.py` against their own databases in that container. `faults.py` includes `server_retry_interleaving`.
- The M0b unit tests (46), in a temporary Python 3.12 virtual environment.
- `test_qualification` (101), with the default `TMPDIR`.
- `qualification_inputs.py --verify` (inputs commit `48a765c8`) and `baseline.py --verify` (D10 is still `0bd1208d`).
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift` (788 packages, 34 component records, 69 asset files, no drift), `cargo deny check licenses`, and the license digest binding against the last three lines of `rust/evidence/m0a/licenses.txt`.
- Lizard 1.26.1 with Codacy's limits, over the 128 Rust, Python and mockup-test files in Git: no function over 50 NLOC or 8 parameters, and no file over 500 NLOC.
- `bun run docs:check` (101 public guides).

The M0b series for this build is recorded in the next section once it has run.

### M0b series

**M0b has a qualifying pair on `760470d3`.** It is `760470d3`, the resolution commit above, and carries every code change of PR #146. The plan was the reading-rule series' plan, fixed before the first trial: senders alternated from Mira until each direction had three attempts, a direction without a clean capture went on to at most six, and before each start the operator waited up to 30 minutes for the load to fall to 6.5, with the gate alone deciding admission. The operator was registered for 23:00, then stopped before its first trial and restarted at 16:20, when the load was 2.79. Only the start time changed. Every trial was admitted on its first gate sample, at loads of 2.89–6.51, and completed. Trials 1–5 in both directions were contended, and Mira 5 also needed one extra retry, so both directions ran to six. Trial 6 was the first clean capture in each: Mira 121.743551 ms, Theo 128.04331 ms. Medians over all six were 233.145954 ms and 194.994286 ms. `75d77f21` archives all twelve attempts, moves the pair into the top-level sender directories with its trees in the ledger, and moves the `9c594d1a` pair to `supplemental/9c594d1a`. Details are in the [series note](../../rust/evidence/m0b/jump-control.md). The series ran in the late afternoon, with peak capture loads of 5.17–16.71, so its p95 values do not compare with the overnight `9c594d1a` series. These are local diagnostics on a shared WSL host, so Checkpoint B still needs reference hardware.

`python -B m0b/provenance.py --verify --strict` exits 0 at `75d77f21` with and without `--require-retained`. This section is a documentation-only commit, so it cannot record its own check. The local Mira diagnostic and `--strict --local-capture mira` at the resulting head are reported with the PR handoff.

# Design-refiner pass on the jump-control resolution, 22 December 2026

Input: `d95d1748` (defect 20) and `48a765c8` (defects 15–19 and owner decisions 1, 2 and 4), reviewed at `b88732b7`. This is the last design pass before the end-of-PR council, so it looks only at what a reader would actually run into, including keyboard, screen reader, voice and switch users. Owner decisions 1–5 from 21 December are binding and are not reopened: S1, the "Marked as read" speech and its hint, no confirmation or undo, S3, and not adopting S2. The reference points are the same as before: 01g, Slack, Teams, Discord and iMessage, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** Paths below are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/`, `mockups/` or a pinned crate name such as `gpui-0.3.0/` or `accesskit_windows-0.34.0/`. All of these are the versions in `rust/Cargo.lock`.

## Defects found and left for the next code round

| # | Severity | Where | What happens | Expected | Recommended fix and test |
|---|---|---|---|---|---|
| 21 | Medium (accessibility) | `chat/live/jump.rs:245-249` (`escape_marks_read`: `marked_read`, then `w.focus` on the composer), `chat/live/arrivals.rs:164-167`; `accesskit_consumer-0.38.0/src/tree.rs:651-680`, `accesskit_windows-0.34.0/src/adapter.rs:315-325, 342-346`, `accesskit_macos-0.26.3/src/event.rs:35-43, 299-323` | Esc on the jump control is the one Esc path that also moves focus. Both changes land in one handler, so the next frame sends one AccessKit update carrying both. AccessKit emits node changes before the focus move. On Windows that means `UIA_LiveRegionChangedEvent` for "Marked as read" and then `UIA_AutomationFocusChangedEvent`. On macOS it means a medium-priority announcement and then a focus notification. NVDA and Narrator cancel queued speech when focus moves, and VoiceOver lets focus speech interrupt a medium-priority announcement. So the reader most likely hears "Message #design-review, edit text" and not "Marked as read". This is the path the hint teaches: the description "Escape marks all as read" is spoken only on the control, so a screen reader user who learns Esc from it presses Esc right there. The event order was confirmed by reading the code. Whether each screen reader drops the speech still needs a check on real hardware. | The status message is heard after the focus announcement (WCAG 4.1.3, heuristic 1). | Cancel the batch at once, as now, so no arrival count can slip in. On the control path, set `spoken = MARKED_READ` only after the frame that moved focus has been drawn, for example with `w.on_next_frame`, so the live-region change arrives in a later AccessKit update than the focus move. The composer and message paths do not move focus and can stay as they are. Test `escape_on_the_control_speaks_after_focus_lands`: Shift+Tab to the control, press Esc, draw one frame, and assert that focus is on `composer` while `live-arrivals` is still empty. Draw again and assert "Marked as read". In `fixtures/reader.md`, add a step for NVDA, Narrator and VoiceOver: Esc on the control should speak the composer and then "Marked as read". |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| S1: total count, oldest target | Kept, as owner decision 1. The number on the control is always what Esc clears, so the control and Esc never disagree. The chevron agrees with the motion in every focused-window case, because an oldest unread row that is fully on screen gets read on the next paint and stops being the target. One residual case is acceptable. In an unfocused window held at the New line, which is the state `gpui-m0b-jump.png` shows, the control says "20 new messages" with a down chevron while its target is already at the top. GPUI delivers that first click on both macOS (`acceptsFirstMouse`, `gpui_platform_macos-0.3.0/src/window.rs:4000`) and Windows (`MA_ACTIVATE`). The click lands on the same row, so nothing scrolls. The window becomes active, the visible rows are read, and the control drops to what is left below. The reader ends up exactly where a jump should leave them, and the second click goes down. Retargeting this case would break S1's "always the oldest". |
| The 34 px of context | Kept. `gpui-m0b-jump.png` shows the previous message's last line ("hike.") whole, between the call banner and the New line. A single word with no author is a thin reminder of where the reader left off, but the New rule carries the meaning, and the line's job is continuity: earlier content you have read sits just above. A whole previous message would push the first new message down by up to a screen on long pastes. The 34 px holds only while the previous row ends in a line of body text. Live rows are built with no attachment and no reactions (`chat/live/reconcile.rs:180-187`), so that is always true today. See the later item. |
| Deferred landing and re-landing | Kept. It does not fight the reader's own scrolling. GPUI's wheel handler moves the scroll anchor straight away (`gpui-0.3.0/src/elements/list.rs:859-885`), and a width change invalidates heights without rewriting the anchor (`list.rs:1542-1563`). So `lay_out_landing` and `settle_landing` see any scroll and drop the request. Probe A sent a 120 px wheel scroll after a jump but before its first layout at 760 px: the view stayed at the reader's offset, `(23, 82 px)`. Probe B sent the same scroll one frame after the jump: the view stayed at `(23, 48 px)`, and the landing was not applied again. Without the wheel scroll (probe C), the target landed with a 34 px gap. After a width change, the row first appears at the top and then moves 34 px down one frame later. The shift happens once, with no animation, so it reads as part of the landing. In one rare case the request settles without a real layout: when it belongs to a view that does not paint, such as the hidden pane of a collapsed split, the comment at `chat/live/arrivals.rs:218` does not hold. Returning to the conversation lands every displayed view again (`land_on`), so the only exposure is a second Design view revealed when a split expands while another pane already shows Design. |
| "Marked as read" from the composer or a message | Kept. Neither path moves focus, so the polite region is spoken without competition. Esc stays silent when there is nothing to clear. Saying "Nothing to mark" would be noise, and Esc then passes on to other handlers. The phrase does not name the conversation. It follows the reader's own key press in the view they are in, so the context is already clear. |
| Focus recovery to the composer | Kept. The composer is the control's Tab successor, so this matches what Fluent 2 and Apple HIG do when a focused control goes away, and the composer's focus ring shows where focus landed. The move is silent. When another device read the rows, a screen reader user hears the composer's name with no reason given. Explaining it would mean speaking about a change the reader did not make, and the vanished control already says that nothing is left to jump to. A pointer press now focuses the tracked handle before the click moves focus to the composer, as `.focusable()` did before, so the recovery also covers a control that disappears between press and release. |
| Assistive activation takes the keyboard path | Kept. An AccessKit `Click` does not say which assistive technology sent it. VoiceOver, Narrator and Orca users need focus on the target row, or they lose their place. Voice Control, Windows Voice Access and Switch Control users also take this path. For them, focus on a row means a following "type …" dictation has no field until they say "click Message". That costs one command, against a screen reader user losing their place entirely. The unit test calls `assistive_activation` directly, so the `on_a11y_action` wiring is covered only by the VO-Space step in `fixtures/reader.md`. In the same session, the Windows check should confirm that NVDA and Narrator speak the description, which AccessKit exposes as `UIA_FullDescriptionPropertyId` (`accesskit_windows-0.34.0/src/node.rs:1310`). |
| S2 not adopted | Kept, as owner decision 5. The reasons given (a frame of lag, views that do not paint, rows without a paint hook) are sound, and nothing in this pass reached the end-anchor path in a way a reader could see. `above()` moves the anchor and restores it inside render. That does not affect following, because `ui-gpui` never sets a `FollowMode`, and it does not affect pending scrolls, because `set_scroll_anchor` carries them over (`list.rs:955-985`). |
| `ours_from_this_device` (`d95d1748`) | Kept. Readers see no change. The old check counted any known row with the same author and ID. The set counts only this device's operations, so a reconnect snapshot that replays another device's post calls `caught_up` again. That has no effect, because `through` only rises and `retain` never lowers it. The set is never pruned within a session, but it grows by one short ID per local send, which is negligible. |

## Later item

- **Context for rows that end in something other than text.** When live rows gain reactions, attachments, a "4 replies" link or an "edited" marker, the bottom 22 px of the previous row will show the bottom of a chip or card, not a line of text. At that point, measure the previous row's last body line instead of assuming `ROW_PADDING + COPY_LINE`. This needs no change in PR #146.

## Questions for the owner

1. **Should the hint say "this conversation" instead of "all"?** Today it reads "Escape marks all as read" (`chat/live/jump.rs:13`, `fixtures/controls.txt:307, 309`, `fixtures/reader.md:140`). In Slack, Esc marks the current channel read and Shift+Esc, "Mark all messages as read", clears every channel. So a reader who knows Slack can take "all" to mean every conversation, which in Aulora it never does. Apple HIG asks hints to describe the result precisely. *Recommendation:* "Escape marks this conversation as read". It changes no pixels, keeps decision 2's design, and needs three fixture lines and the constant. If "all" was chosen on purpose, keep it. It stays accurate while only Design is live.

## Checks for this pass

On `b88732b7` with a clean tree:

- `mockups/rust-app/shots/gpui-m0b-jump.png` was inspected. It shows a whole context line ("hike."), the New rule, and the control reading "20 new messages" with a down chevron while its target is on screen. The window is unfocused. This is the state behind the first item under Kept deliberately.
- Three throwaway probes in a temporary `chat/live/tests/read_state/probe.rs`, registered temporarily in `chat/live/tests/read_state.rs`. Each one resized from 1100 px to 760 px while scrolled up with 20 arrivals, then jumped. A sent a real `ScrollWheelEvent` of 120 px before the first layout, B sent the same scroll after one frame, and C was the control with no scroll. They ran with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture --test-threads=1`, and probe B ran again with a print of the pending landing. Results: A `(23, 82 px)` and B `(23, 48 px)`, both kept as the reader scrolled them, and C at a 34 px gap. In the test harness, one `draw` already settles the landing (the pending request was `None` after one frame), so B could not separate the layout frame from the settle frame. The reasoning above rests on GPUI's synchronous anchor update. Both runs passed.
- Then the probe file was deleted and `chat/live/tests/read_state.rs` was restored with `git checkout`. `git status` was clean afterwards.
- Defect 21 and the description mapping were checked by reading AccessKit 0.38.0/0.34.0/0.26.3 and GPUI 0.3.0 in the Cargo registry. No screen reader was run.
- The full workspace suite and `m0b/provenance.py` were not run, because no Rust file changed. This pass created no files in `/tmp`.

## Resolution of the council review and defect 21, 22 December 2026

The end-of-PR council (Astra 6.3 high, Opus 5.5 high, DeepSeek) asked for changes to `b88732b7`. This round resolves every council item, defect 21 and the owner question above. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/`. Commits: `a011e166` (provenance), `9ff60a74` (GPUI), `f2b2532a` (reader fixtures), `7d35e00c` (inputs pin), `9968cb8c` (GPUI evidence) and `6fd7c1f0` (M0b series).

| Item | Status | Change | Regression tests |
|---|---|---|---|
| P1, an edit in the commit that supersedes the pair | Fixed | The span walk now excludes only the parents of each later build transition (`rust/m0b/spans.py:51-54`, `after`), so the transition commit itself is checked. Every parent must also hold the recorded trees (`spans.py:139`). The checks moved from `provenance.py` to `spans.py`. The README sentence "A later edit fails even when it also updates the record" is true again, and now names the transition commit. | `test_edit_in_the_commit_that_supersedes_the_pair_fails` (`rust/m0b/test_attempts.py:226`): notes, build a with the pair, then build c with a swapped Theo report. It fails on the old walk. |
| P2, superseded series and ledger summaries | Fixed | `verify_superseded` (`spans.py:209`) freezes every build that has been current, using the same `--full-history --topo-order` spans. From each later transition on, no commit may change `supplemental/<build>`, and the build's ledger entry, compared without its `tree` record, must match every parent of the transition (`frozen_series`, `spans.py:185`). The one allowed change is a single archive of the build's pair (`archival`, `spans.py:153`). Its parent must have recorded the pair and must pass the pair rule. The archived trial must hold the top-level files by object ID and every CSV byte for byte in `traces.zip` (`archived_as`, `spans.py:71`). Series from before `current.txt` named a build, and `supplemental/contended`, have no span, so `PREDATES_SPANS` (`rust/m0b/provenance.py:241`) pins their trees. The tree "record" is the tree that the transition's parents hold. A new ledger key would itself be a change to superseded entries. The real history passes, including the `5ebc6ec2` and `9c594d1a` archives. | `SupersededSeries` (`test_attempts.py:242`): an edited superseded trial with its digest and summary, an edited superseded summary (later, and in the transition commit), a legitimate in-span change, and an archive whose CSV differs from the recorded capture. |
| G1, focus on a tall final row | Fixed | `Timeline::pinned` (`chat/live/arrivals.rs:232`) counts a focused last row only before it has a layout (`:243`). Otherwise its bottom edge must be visible. | `keyboard_jump_onto_a_tall_final_row_is_not_pinned` (`read_state/share.rs:43`): at 1440 × 900, a keyboard jump onto a 1,230 px final row in the 598 px viewport, then an arrival. The view and focus stay. |
| G2, focus lost on Denied or a dropped row | Fixed | `clear_live` keeps the control's focus handle (`chat/live.rs:260`) and retires the rows' handles (`:261`). `trim_history` retires the rows a snapshot drops (`chat/live/reconcile.rs:95`). Each frame, `keep_focus_on_the_conversation` (`chat/live/jump.rs:215`) moves focus to the composer when a retired row or a missing control had it. | `focus_moves_to_the_composer_when_access_is_denied_on_the_control` and `focus_moves_to_the_composer_when_a_snapshot_drops_the_focused_row` (`read_state/focus.rs:8, 21`): focus is on `composer`, and Tab reaches "Add to message". |
| G3, the unfocused hold above pending drafts | Fixed | `Reading::hold_new` (`arrivals.rs:52`) marks the hold that the arrival just set. `follow` applies it before the manual-scroll exception (`arrivals.rs:401`), because a row inserted above the view was not scrolled past by the reader. | `unfocused_hold_lands_on_an_arrival_above_pending_drafts` (`read_state/window_focus.rs:63`): 30 pending drafts, an arrival while unfocused, which lands with context, and then it is read on refocus with no control. |
| G4, End on a timeline row | Fixed (owner decision) | `Shell::row_key` (`chat/timeline.rs:109`) handles Up, Down, Home, End, Page Up and Page Down on a focused message. Home and End go to the first and last loaded message. Page Up and Page Down scroll by a viewport and focus the first message that starts in view, and they also work from GPUI's end anchor (`Timeline::page`, `:148`). Rows route their keys there (`chat.rs:408`). The composer's caret keys are unchanged. `fixtures/reader.md` reaches a message with Shift+Tab and presses End. | `skipped_above("End")` (`read_state/jump.rs:8`) now presses real keys: Shift+Tab to a message, End, then Tab back to the composer. `home_end_and_page_keys_move_through_the_timeline` (`read_state/focus.rs:37`) covers all four keys and checks that the composer keeps focus. The control manifest and the focus replay are unchanged apart from the replay's comment. |
| G5 and defect 21, "Marked as read" | Fixed | The status text has a `drawn` flag, which `Batch::frame` sets in each frame (`arrivals.rs:206`). An arrival clears "Marked as read" only after it has been drawn (`arrivals.rs:476`, `:491`). Esc on the control cancels the batch at once, empties the region and moves focus. The confirmation is set in the frame after the one that draws the focus move (`marked_read_after_focus`, `arrivals.rs:189`; `jump.rs:264`). `fixtures/reader.md` adds NVDA, Narrator and VoiceOver steps. | `escape_on_the_control_speaks_after_focus_lands` and `marked_as_read_is_drawn_before_an_arrival_can_replace_it` (`read_state/announcements.rs:80, 98`) |
| G6, a retry and the watermark | Fixed | The `Saving::Retry` branch calls `caught_up(head)` at the local save (`chat/live/delivery.rs:138`), as decision 2 does for a first send. | `manual_retry_reads_through_the_head_at_retry_time` (`read_state/own_posts.rs:70`): a failed send, then 25–26 arrive while Design is hidden. Try again at head 26 reads them and clears the New line. |
| G7, owner question 1 | Done | The description is "Escape marks this conversation as read" (`jump.rs:14`, `fixtures/controls.txt:307, 309`, `fixtures/reader.md`). | `escape_says_marked_as_read_once_and_the_control_hints_at_it` compares with the constant, and the `liveJumpDown` and `liveJumpUp` manifest entries match. |
| T1, the batch timer's generation | Fixed | The timer calls `Shell::end_batch(generation)` (`arrivals.rs:506`). | `cancelled_batch_timer_never_speaks_for_a_later_batch` (`read_state/announcements.rs:31`) calls `end_batch` with the stale generation after a new batch has started. It asserts that nothing is spoken, then that the new batch speaks on time. |
| T2, the control's handlers | Fixed | The control has a debug selector (`jump.rs:285`). Its accessibility listener comes from `assistive_click` (`jump.rs:323`), which in tests also records the listener it registers under `ASSISTIVE_ACTION` (`jump.rs:308, 317`). GPUI 0.3.0 still has no public way to send an AccessKit action. | `pointer_jump_keeps_focus_in_the_composer_and_keyboard_jump_moves_it` (`read_state/jump.rs:134`) uses a real click at the control's bounds and a real Enter. `assistive_technology_activation_lands_where_the_keyboard_does` (`:199`) calls the listener that the rendered control registered. |

Each new or changed test was checked against its fix. With each fix reverted in turn, the named test fails: P1 (the `^end` walk), P2 (no superseded check), G1, G2 for the control and for the row, G3, G4, G5 for the control and for the drawn guard, G6, T1 (no generation guard), and T2 (pointer always keyboard, keyboard always pointer, the listener calling the pointer path, and a different registered action). The in-span P2 test is a positive control and passes either way. They all pass with the fixes in place.

### Evidence

`7d35e00c` re-pins the qualification inputs at `f2b2532a`, for `controls.txt`, `focus.txt`, `reader.md` and `chat.rs`. `9968cb8c` refreshes `gpui.txt` for build and inputs `f2b2532a`. Manifest, tab-stop and popup counts are unchanged. 77 scripted live Design cases pass, up from 69. All three offline captures and all eight live captures match the checked-in PNGs byte for byte. The 01g mockup did not change, so its browser suite was not rerun.

### Checks for the resolution

One consolidated pass ran at `9968cb8c`, one step after another, reusing the existing build. These pass:

- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- A single `cargo test --workspace --all-targets --locked`, with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 184 passed, 0 failed and 5 ignored, including `private_stream`. The three ignored screenshot tests passed separately before the evidence refresh.
- `recovery.py` and `faults.py`, each against its own database in that container. `faults.py` includes `server_retry_interleaving`.
- The M0b unit tests (59), in a temporary Python 3.12 virtual environment.
- `test_qualification` (101), with the default `TMPDIR`.
- `qualification_inputs.py --verify` (inputs commit `f2b2532a`) and `baseline.py --verify` (D10 is still `0bd1208d`).
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift` (788 packages, 34 component records, 69 asset files, no drift), `cargo deny check licenses`, and the license digest binding.
- Lizard 1.26.1 with Codacy's limits, over the 130 Rust, Python and mockup-test files in Git. No function is over 50 NLOC or 8 parameters, and no file is over 500 NLOC.
- `bun run docs:check` (102 public guides).

### M0b series

**`9968cb8c` has no qualifying pair.** The plan was fixed before the first trial. Senders alternated from Mira, with three attempts each and up to six for a direction without a clean capture. The series started as soon as the load was at or below 6.5, and the gate alone decided admission. The first launch, at 05:54 UTC, did not put the staged Xvfb on `PATH`. Mira 1–2 and Theo 1–2 failed with "Xvfb exited" before any gate sample, so they took no measurement. Provenance cannot register an attempt of the current build without a gate record. Those four directories were set aside unchanged on the capture host, and the [series note](../../rust/evidence/m0b/council.md) records them. The operator restarted under the same plan at 05:57 UTC. All twelve registered trials were admitted on their first sample at loads of 4.13–5.83, and all completed. Every one had warning or contended intervals: three Theo trials only warned, and nine trials were contended. Both directions therefore ran to six. The median p95 was 262.06 ms for Mira and 254.73 ms for Theo, with peak loads of 5.76–10.16. `6fd7c1f0` archives all twelve. The `760470d3` pair stays in the top-level directories as historical captures.

`python -B m0b/provenance.py --verify --strict` exits 0 at `6fd7c1f0`. With `--require-retained` it exits 2 with "no qualifying pair for the current build". This section is a documentation-only commit, so it cannot record its own check. The local Mira diagnostic and `--strict --local-capture mira` at the resulting head are reported with the PR handoff.

# Design-refiner pass on the council-round UI changes, 23 December 2026

Input: the UI parts of `9ff60a74` and `f2b2532a`, reviewed at `ba5df9c8`. This short final pass covers only what a reader would hit: the new timeline keys, focus recovery after a denial or a dropped row, the "Marked as read" timing, the tall-row pinning rule and the retry read-through. Owner decisions from 21 December and the council resolution above are binding. The reference points are the same as before: 01g, Slack, Teams, Apple HIG, Fluent 2, WCAG 2.2 AA and Nielsen's heuristics.

**No code changed in this pass.** Paths below are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/` or a pinned crate name such as `gpui_platform_macos-0.3.0/`.

## Defects found and left for the next code round

| # | Severity | Where | What happens | Expected | Recommended fix and test |
|---|---|---|---|---|---|
| 22 | Medium (keyboard) | `chat.rs:405-412` (the row's `on_key_down`), `chat/timeline.rs:109-141` (`row_key`); `commands/keys.rs:130-131` | `row_key` matches the key name only and ignores modifiers. Every row key now stops propagation, and Page Up and Page Down always return a target. So on Windows and Linux, Ctrl+Page Up and Ctrl+Page Down, which cycle tabs everywhere else in the shell, page the timeline instead whenever a message or a button inside one (such as "More actions") has focus. Probe: from the composer, Ctrl+Page Down moved the active tab from 0 to 1. From `row.2023` it left the tab at 0 and kept focus on the row. Before `9ff60a74` the row handled only Up and Down, which no shortcut uses with a modifier, so this is new. Shift+Home, Ctrl+Home and similar combinations are also taken as plain keys. | Modified keys fall through to the shell, as they do for `scroll_document` (`commands/keys.rs:187`). Tab cycling works from any focus position (Nielsen 4, consistency). | In the row listener, call `row_key` only when `e.keystroke.modifiers == Modifiers::default()`. macOS keeps working: GPUI reports Fn+arrows as plain `pageup`, `pagedown`, `home` and `end` and clears the function flag for them (`gpui_platform_macos-0.3.0/src/events.rs:361-363`). Test `ctrl_page_keys_on_a_message_switch_tabs` (not on macOS): Shift+Tab to a message, press Ctrl+Page Down, assert the active tab changed, then press Ctrl+Page Up and assert it is back. Also assert that Shift+End on a message leaves focus where it was. |
| 23 | Medium (accessibility) | `chat/live.rs:184-194` (`Update::Denied` and `PurgeFailed`), `chat/live/delivery.rs:215`, `chat/live/jump.rs:215-238` (`keep_focus_on_the_conversation`, called from `chat/live/arrivals.rs:272`), `overlay/render.rs:356-375` | This is defect 21's pattern on a path G5 did not cover. When access is denied while the jump control or a message has focus, the same frame draws "You don’t have access to this channel" in the polite `announce` region and moves focus to the composer. Probe: the first frame after `Update::Denied` already had focus on `composer` and the region set to the denial text, so both reach AccessKit in one update, node changes first. NVDA and Narrator cancel queued speech on the focus event, and VoiceOver lets focus speech interrupt the announcement. So a screen reader user most likely hears "Message #design-review, edit text" and no reason, while sighted users see the denial in the status row. They find out only by typing and pressing Enter, which announces the denial again (`delivery.rs:85`). `PurgeFailed` takes the same path. `fixtures/reader.md` says focus moves to the composer on a denial but does not ask for the denial to be heard. | The denial is heard after the composer's focus announcement (WCAG 4.1.3, Nielsen 1 and 9). | Reuse the existing repeat mechanism. When `keep_focus_on_the_conversation` moves focus and `feedback.announcement` is not empty, set `feedback.repeating = true`. `overlay/render.rs:356-364` then draws the region empty in this frame and restores the text in the next frame, which is a later AccessKit update. Only the focus-moving path changes. Test `denial_on_the_control_speaks_after_focus_lands`: Shift+Tab to the control, push `Update::Denied`, and draw one frame. Assert that focus is on `composer` and the `announce` region is empty. Draw again and assert the denial text. Add the same test for a focused message. In `fixtures/reader.md`, add denial on the control to the NVDA, Narrator and VoiceOver step: the composer first, then "You don’t have access to this channel". |
| 24 | Medium (keyboard, WCAG 2.4.11) | `chat/timeline.rs:148-160` (`Timeline::page`) | Page Down and Page Up focus "the first message that starts in view". When a message taller than the view fills it, no message starts in view. `page` then focuses the next message, which is entirely below the view. Probe at 1440 × 900 with the 1,230 px long paste at index 12 and a 598 px view: Page Down from `row.2007` scrolled to `(12, 92 px)` and focused `row.2013`, which was not painted. Its top is about 540 px below the view. The focus ring is off screen while the view shows the middle of the paste, and a screen reader reads the message the sighted reader cannot see. The next Page Down focused `row.2013` again. Any long paste triggers this. | The focused message is at least partly visible after every Page key (WCAG 2.4.11 Focus Not Obscured, minimum). | In `page`, when the candidate row has no bounds or starts at or below the view's bottom edge, focus `top.item_ix` instead, because that is the message filling the view. Page Up needs the same rule. Test `page_keys_through_a_tall_message_keep_focus_in_view`: put the `TALL` body at index 12 of `history()`, press Home on a message, then press Page Down until the end. After each press, assert that the focused row has bounds that intersect the viewport. Repeat with Page Up back to the top. |

## Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| Timeline keys and screen-reader modes | Kept. NVDA and JAWS treat a native UIA window as an application, with no virtual buffer, so plain keys reach the focused row. VoiceOver and Orca put their own navigation behind the VO or Orca modifier. Narrator's scan mode is a mode the user switches on, and taking arrows and Page keys is expected there. Rows are not text fields, so a plain Home or End on a row takes nothing from any assistive technology. With defect 22 fixed, modified forms pass through as well. |
| macOS conventions | Kept. Fn+Up, Fn+Down, Fn+Left and Fn+Right reach the row as plain Page Up, Page Down, Home and End (see defect 22), which is the Mac route to these keys. Cmd+Up and Cmd+Down are not added. Apple defines them for documents and text, not for lists, and after defect 22 they stay free. |
| The composer | Kept. The keys are bound on rows only. `home_end_and_page_keys_move_through_the_timeline` checks that Home, End, Page Up and Page Down still move the caret in a draft and leave the view alone. |
| "Marked as read" timing | Kept. Read against the code, it works as intended. Esc on the control empties the region and moves focus in frame N, and `Batch::frame` sets the text in frame N+1, so the confirmation arrives in its own AccessKit update (`arrivals.rs:189-224`). An arrival can clear the text only after it has been drawn (`arrivals.rs:476-480`), and the batch then speaks the count about a second later. The composer and message paths still speak at once, because they do not move focus. Hardware confirmation stays with the NVDA, Narrator and VoiceOver step in `fixtures/reader.md`. Defect 23 applies the same rule to the denial message. |
| Silent focus recovery from a vanished control | Kept, as on 22 December. The control's Tab successor gets focus, and the vanished control already says nothing is left to jump to. |
| A dropped row sends focus to the composer | Kept for now. Neither `rust/crates/sync` nor `rust/crates/protocol` bounds the snapshot to a window, so a reconnect drops a row only when the server deleted it. That is rare, and the composer is a predictable landing place. When message deletion ships, or snapshots get a window, move focus to the nearest surviving message instead: the next one, else the previous one, else the composer. That is the ARIA list pattern, Fluent's guidance and what Slack does, and it keeps a reader's place in long history. |
| Tall-row pinning | Kept. "At the end" now means the bottom of the last message is visible, or focus is on it before it has a layout. That matches how readers judge it in Slack and Teams: a keyboard jump onto the top of a long final paste is not at the bottom, so an arrival does not pull them away from what they are reading. Once they scroll to its end, following resumes. |
| Retry reads through the head | Kept. The only way to retry is the "Try again" button on the failed message in a displayed view (`chat/live/delivery.rs:266-281`), so a retry is the same deliberate act as a first send under owner decision 2. Posting marks the conversation read in Slack and Teams. Messages that arrived during the failure sit just above the failed one, next to the button the reader pressed. |

## Questions for the owner

None. The three defects have standard answers.

## Checks for this pass

On `ba5df9c8` with a clean tree:

- Three throwaway probes in a temporary `chat/live/tests/read_state/probe.rs`, registered temporarily in `chat/live/tests/read_state.rs`, run with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture --test-threads=1`. All passed, because they only print. Defect 22: Ctrl+Page Down cycled tabs from the composer but not from `row.2023`. Defect 23: three frames after `Update::Denied` with the control focused, frame 0 already had focus on `composer` and the denial text. Defect 24: Page Down through a 1,230 px message at index 12, rerun after the first version reused seq 13, which gave a misleading result.
- Then the probe file was deleted and `chat/live/tests/read_state.rs` was restored with `git checkout`. `git status` was clean afterwards.
- The macOS key mapping was checked in `gpui_platform_macos-0.3.0` in the Cargo registry. No screen reader was run.
- The full suite and `m0b/provenance.py` were not run, because no Rust file changed. This pass created no files in `/tmp`.

## Resolution of the second council review and defects 22–24, 23 December 2026

The council re-check (Astra 6.3 high, Opus 5.5 high, DeepSeek) of `0a789705..ba5df9c8` and the design-refiner pass above found the items below. This round resolves all of them. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `rust/`. Commits: `e0477aea` (GPUI), `aaee1eb2` (provenance), `af47d8c4` (the 9968cb8c setup failures), `fc77eb53` (inputs pin), `aa2560f1` (GPUI evidence), `1d2dd34b` (a docs link fix), `b2932af1` (first M0b series), `b077c41d` (this section), `9f5ab14a` (the operator-log fix), `940efd93` (second series), `1dc6de78` (the late-log rule fix) and `46395b04` (final series). The operator-log correction below explains the last four.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| R1, superseded entries could be deleted, and a build could become current again | Fixed | `verify_superseded` (`rust/m0b/spans.py:264`) takes the builds from the history of `current.txt`, not from the ledger. Every superseded build must keep its ledger entry, and its series is frozen. No build may become current twice, including the current one (`REPEATED`, `:32`). A ledger entry that never became current must be the current build or a pinned series. `provenance.py:438-440` passes the pre-`current.txt` builds and the pinned series. | `test_deleting_a_superseded_entry_with_its_directory_fails`, `test_a_build_that_becomes_current_again_fails` (A → B → A with rewritten A evidence) and `test_a_ledger_entry_that_was_never_current_must_be_pinned` (`rust/m0b/test_spans.py:32, 42, 52`) |
| R2, the four Xvfb launch failures (owner decision: count them, keep them in Git) | Done | Pre-gate setup failures live in `xvfb/<build>/<sender>/<attempt>` beside the `1c8459db` precedent, with the operator's log. Their ledger rows add `"setup": true` and the digest of `cargo.json` (`rust/m0b/attempts.py:24, 38`). `verify_setup` (`provenance.py:315`) checks each record, not its label: exactly `cargo.json` and `failure.txt`, one exception name, and a Cargo manifest for the series build with the gated trials' binaries (`:389`). The gate writes `gate.json` after every sample and only an admitting sample starts the clients, so such an attempt was never admitted. `verify_setup_logs` (`:254`) requires the log to name the build and each failure's start and nonzero exit. `frozen_series` freezes these records with the series (`spans.py:234`). `xvfb/0a6990d2` and `xvfb/1c8459db` stay unregistered and are now pinned (`provenance.py:247`). Mira 1–2 and Theo 1–2 are kept byte for byte, and the six completed trials of each direction are renumbered 3–8 with unchanged trees. Each direction reports 6 completed of 8 attempts. The medians are unchanged. `council.md` records it. | `test_registered_setup_failures_are_verified` (a gate record, `HostBusy`, a missing failure and a manifest from another build are each rejected) and `test_classification_follows_the_record_location` (`test_spans.py:113, 139`) |
| R3, a `--no-ff` merge onto a base without `current.txt` | Fixed | `touching` (`spans.py:81`) skips a merge that holds the evidence directory exactly as one parent did while every other parent holds it as its merge base with that parent did (`quiet_merge`, `:65`). Every commit on either side is still walked. | `test_no_ff_merge_onto_a_base_without_current_passes` checks the pair and the superseded series. `test_merge_that_also_changes_evidence_on_the_base_is_walked` (`test_spans.py:78, 84`) is the negative control. |
| R4, focus on a removed row's own actions | Fixed | `keep_focus_on_the_conversation` asks whether a retired row *contains* focus (`chat/live/jump.rs:230`). GPUI still holds the last frame's tree during render, so a focused React, Reply or More actions button counts. This is the same frame, with no new focusable element. | `focus_moves_to_the_composer_when_access_is_denied_on_a_message_action` and `…_when_a_snapshot_drops_the_focused_action` (`read_state/focus.rs:102, 113`) |
| R5 and defect 22, row keys ignored modifiers | Fixed | `row_key` returns early for any modifier other than macOS's function flag (`chat/timeline.rs:126`), so the shell gets Ctrl+Page Up and Ctrl+Page Down. | `ctrl_page_keys_on_a_message_switch_tabs` and `shifted_list_keys_on_a_message_leave_focus_where_it_was` (Shift+End, Shift+Page Down, Shift+Down, Alt+End) (`focus.rs:191, 203`) |
| R6 and defect 23, the denial spoken with the focus move | Fixed | When focus recovery moves focus while the status text has not been drawn, `feedback.repeating` is set (`jump.rs:245`), so the region is empty in that frame and speaks in the next. `Feedback::drawn` (`lib.rs:198`) tracks the drawn generation. `fixtures/reader.md` adds the NVDA, Narrator and VoiceOver step. | `denial_on_the_control_speaks_after_focus_lands` and `denial_on_a_message_speaks_after_focus_lands` (`focus.rs:149, 165`). The second also checks that a denial with focus already in the composer speaks at once. |
| R7 and defect 24, paging | Fixed | `chat/timeline/paging.rs` pages by measured heights. Page Down walks the rows in view (`page_below`, `:86`). Page Up walks up from the top (`page_above`, `:107`). If a row above has no height yet, it shows an estimate so that frame's layout measures the rows (`estimate`, `:129`), and the next frame lands exactly (`settle_page`, `:155`, from `Shell::begin_frame` in `layout.rs:312`). Focus goes to the first row that starts in view, or else the row that fills it (`first_in_view`, `:180`). Raising the list's overdraw instead was tried and rejected, because it changed three tests' premise of unmeasured history. | `page_keys_move_through_a_message_taller_than_the_view` and `page_up_from_the_end_moves_most_of_a_viewport` (100 equal rows, at least 80% of the viewport per press, both directions) (`read_state/paging.rs:92, 126`). Both assert that the focused row intersects the viewport after every press. |
| R8, a batch timer before the first draw after Esc | Fixed | `end_batch` applies the drawn guard and keeps the count (`chat/live/arrivals.rs:542`). `Batch::frame` speaks it in the frame after "Marked as read" (`:233`). `replaceable` also waits while a focus move is pending (`:206`). | `batch_that_ends_before_marked_as_read_is_drawn_waits_for_it` (`read_state/announcements.rs:115`) |
| R9, the test hook was separate from the registration | Fixed | `on_assistive` (`jump.rs:344`) builds one `Assistive` (action and listener). The closure passed to `on_a11y_action` is its only owner, and the test registry keeps a weak reference. With a screen reader connected, GPUI keeps the frame's registrations, so the test reaches exactly what GPUI would call. | `assistive_technology_activation_lands_where_the_keyboard_does` (`read_state/jump.rs:199`) |
| R10, a stale row index | Fixed | Each row's key handler carries its focus handle (`chat.rs:408`). `row_key` finds the row by handle and uses `get` (`timeline.rs:134, 147`). GPUI 0.3.0 draws a dirty window before it dispatches a key (`gpui-0.3.0/src/window.rs:7033`), so normal dispatch could not reach the stale index. The fix is defensive. | `row_keys_find_their_row_by_its_focus_handle` (`focus.rs:225`) calls the handler directly after a snapshot. |

Each new test was checked against its fix reverted on its own. R4, R5, R6, R7 and R8 fail as expected. R9 fails when `on_a11y_action` is removed. R1's three tests fail on the ledger-driven walk. R3 fails without the merge filter ("retained pair changed outside its build's series"). R2's tampering checks fail when `verify_setup` trusts the label. R10's scenario, called with the old render-time indices, panics with "index out of bounds: the len is 15 but the index is 22". The R10 test cannot be reverted in place, because the handler's signature changed. A first R10 test that pressed a real key passed both ways, for the dispatch reason above, and was replaced. All pass with the fixes in place.

### Evidence

`fc77eb53` re-pins the qualification inputs at `e0477aea`, for `reader.md` and `chat.rs`. `aa2560f1` refreshes `gpui.txt` for build and inputs `e0477aea`. Manifest, tab-stop and popup counts are unchanged, and so are `controls.txt` and `focus.txt`. 87 scripted live Design cases pass, up from 77. All three offline captures and all eight live captures were regenerated and match the checked-in PNGs byte for byte. The 01g mockup did not change.

### Checks for the resolution

One consolidated pass ran at `aa2560f1`, one step after another, reusing the existing build. These pass:

- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- A single `cargo test --workspace --all-targets --locked`, with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 194 passed, 0 failed and 5 ignored, including `private_stream`.
- `recovery.py` and `faults.py`, each against its own database in that container. `faults.py` includes `server_retry_interleaving`.
- The M0b unit tests (66), in a temporary Python 3.12.16 virtual environment.
- `test_qualification` (101), with the default `TMPDIR`.
- `qualification_inputs.py --verify` (inputs commit `e0477aea`) and `baseline.py --verify` (D10 is still `0bd1208d`).
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift` (788 packages, 34 component records, 69 asset files, no drift), `cargo deny check licenses`, and the license digest binding.
- Lizard 1.26.1 with Codacy's limits, over the 133 Rust, Python and mockup-test files in Git. No function is over 50 NLOC or 8 parameters, and no file is over 500 NLOC.
- `bun run docs:check` failed on two links to the `xvfb/9968cb8c` directory, because link targets must be files. `1d2dd34b` points them at the operator log, and the check then passed (103 public guides).

### M0b series

**`1d2dd34b` has a qualifying pair.** The plan was fixed before the first trial. Senders alternated from Mira, with three attempts each and up to six for a direction without a clean capture, and every attempt counted, including setup failures. The series started as soon as the load was at or below 6.5, and the gate alone decided admission. Before fixing the plan, the operator checked that the staged Xvfb and xkbcomp were on `PATH` and that their libraries resolved. No launch failed. All six trials were admitted on their first sample at loads of 2.62–5.58, and all completed. Trials 1 and 2 warned in Mira and in Theo 1, and Theo 2 had three extra retries. Trial 3 was clean in both directions, so both stopped at 3/3.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | 1 | 2.62 | 103.498035 | 1 / 0 | 0 | 4.52 | Warning |
| Theo | 1 | 3.42 | 116.815745 | 1 / 0 | 0 | 5.21 | Warning |
| Mira | 2 | 3.93 | 120.158911 | 1 / 0 | 0 | 5.49 | Warning |
| Theo | 2 | 5.58 | 200.24259 | 0 / 0 | 3 | 6.11 | Extra retries |
| Mira | 3 | 4.87 | 133.299957 | 0 / 0 | 0 | 7.34 | Retained |
| Theo | 3 | 5.41 | 126.283856 | 0 / 0 | 0 | 5.37 | Retained |

The median p95 was 120.16 ms for Mira and 126.28 ms for Theo. `b2932af1` makes Mira 3 and Theo 3 the top-level pair with trees `96b417fc` and `831e79c9`, archives the other four trials, and archives the `760470d3` pair as Mira 6 and Theo 6. The [series note](../../rust/evidence/m0b/second-council.md) has the details.

`python -B m0b/provenance.py --verify --strict` exited 0 at `b2932af1`, with and without `--require-retained`. That build was then superseded, as the next subsection explains, and its pair is now archived as `supplemental/1d2dd34b` Mira 3 and Theo 3.

### Correction: the 9968cb8c operator log

After `b077c41d`, CI's Documentation check failed: `xvfb/9968cb8c/operator.log` was missing. The repository's `.gitignore` ignores `*.log`, so `git add -A` had left the log out of `af47d8c4`. Local checks passed only because the ignored file was on disk. On a clean checkout, provenance would also have failed, because `verify_setup_logs` requires the log. 9968cb8c was already superseded, so the R2 freeze forbade adding the log, and the branch history is shared and was not rewritten.

- `9f5ab14a` tracks operator logs (`!rust/evidence/m0b/xvfb/*/operator.log` in `.gitignore`), adds the log unchanged, and pins it by blob ID (`LATE_SETUP_LOGS`, `rust/m0b/provenance.py`). The freeze admits that one file's addition. `test_only_the_pinned_late_log_may_join_a_frozen_series` (`rust/m0b/test_spans.py`) covers it. A fresh clone at `9f5ab14a` passed the ledger checks.
- That change is in `m0b`, so the series was recorded again on `9f5ab14a` under the same plan. Mira completed 3/3 with trial 1 clean (132.70 ms). Theo completed 6/6 with no clean capture, and trial 6 had 98 extra retries, so that build had no pair (`940efd93`, [note](../../rust/evidence/m0b/operator-log.md)).
- Strict verification at `940efd93` then failed with "superseded series changed … 9968cb8c". The first rule required every later transition's parents to lack the log, and `940efd93`'s parents held it. My test had only one transition after the addition. `1dc6de78` replaces the rule with `late_addition` (`rust/m0b/spans.py`): exactly one commit after the span may touch the log, adding exactly the pinned blob, which HEAD still holds. The test now adds a later transition and fails under the first rule. Before recording, a temporary clone checked the code commit and a simulated next transition. Both passed.
- The series was recorded a third time, on `1dc6de78`, under the same plan. No launch failed, and every trial was admitted on its first sample at loads of 2.80–5.10. Mira trial 4 (120.753232 ms) and Theo trial 5 (143.599245 ms) were the first clean captures. Mira completed 4/4 with median p95 150.80 ms, and Theo 5/5 with 153.08 ms. `46395b04` makes them the top-level pair, with trees `95f022d2` and `81f8d0ff`, and archives the `1d2dd34b` pair ([note](../../rust/evidence/m0b/late-log.md)). The client code is the same on `1d2dd34b`, `9f5ab14a` and `1dc6de78`. Only `m0b` differs.

After the correction, the M0b unit tests (67) pass in the temporary virtual environment, Lizard with Codacy's limits passes on the changed `m0b` files, and `bun run docs:check` passes (106 public guides). `python -B m0b/provenance.py --verify --strict` exits 0 at `46395b04`, with and without `--require-retained`. No Rust code changed after the consolidated pass. This amendment is a documentation-only commit. The local Mira diagnostic and `--strict --local-capture mira` at the resulting head are reported with the PR handoff.

## Design-refiner pass on R4–R8, 24 December 2026

A short final pass over the user-facing changes in `e0477aea` (R4–R8 above), on `3af1b00c`. Paths are relative to `rust/crates/ui-gpui/src/`. Only defects a reader would hit are listed.

### Defects found and left for the next code round

| # | Severity | Where | What happens | Recommended fix | Test |
|---|---|---|---|---|---|
| 25 | Low (accessibility) | `chat/timeline/paging.rs:71` and `:150` (`estimate` returns its top row), `chat/timeline.rs:156` (`row_key` focuses it), `chat/timeline/paging.rs:206-208` (`settle_pages` focuses again) | When Page Up needs the one-frame estimate, focus moves twice: first to the estimate's top row, then to the real target a frame or two later. Probe with 120 rows (every fourth one a long paragraph) at a 598 px view, focus on the last row: the first Page Up focused `row 111` for two frames, then `row 112`. The third press did the same (103, then 104). A screen reader gets two focus changes about 16 ms apart, so the reader can hear the start of the wrong message cut off before the right one. Sighted readers see only the one-frame scroll shift, which is kept below. | While a Page Up is pending, leave focus where it is: on the estimate path, `page` returns the row that already has focus, and `settle_pages` moves focus once when the page lands. Its existing guard (focus still on one of the view's rows) already handles a reader who moves first. Focus is off screen for those one or two frames, which nobody can see. | In `read_state/paging.rs`, build that mixed history, focus the last row, press Page Up, then draw frame by frame and record the focused row after each frame. Assert that each press changes focus exactly once and that the final row intersects the viewport. It fails today on the first press (119, then 111, then 112). |

### Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| R4: focus on a dropped row's action buttons goes to the composer | Kept. `contains_focused` on the retired handle covers React, Reply and More actions in the same frame, with no new focusable element. The landing place was settled on 23 December ("A dropped row sends focus to the composer"). |
| R5: every modifier except macOS's function flag passes on | Kept. Ctrl+Page Up and Ctrl+Page Down reach the shell's tab cycling, as everywhere else in the app. Shift, Alt and Cmd forms have no list meaning, so passing them on takes nothing away. Fn arrives with every arrow and page key on a Mac keyboard, so masking only that flag is the Mac route to these keys. |
| R6: the denial speaks one frame after focus lands | Kept. The empty frame is what lets the focus announcement finish before the polite region speaks. The toast is drawn in the first frame, so sighted readers lose nothing. Only an announcement made in the same frame is held back (`unspoken` at `chat/live/jump.rs:241`), so older text is not repeated. |
| R7: the estimate frame for unmeasured rows | Kept. In the probe, the estimate put the destination's first row at the top, less than one short row away from where the page landed, for one to two frames. That is a small shift, not a jump. Raising the list's overdraw would hide it, but it was tried and rejected on 23 December. Holding Page Up pages from the estimate if a repeat arrives first, which drifts by less than a row and settles on release. |
| R7: Page Down moves one full viewport with no overlap | Kept. The row cut by the bottom edge reappears at the top with the rest of its text, so nothing is skipped. The tests already require at least 80% of a viewport per press. |
| R8: the count follows "Marked as read" in the next frame | Kept. Esc cancels the running batch, so a batch timer (1 s, `chat/live/arrivals.rs:518`) can end before "Marked as read" is drawn only when the window draws nothing for a second after Esc. The text is drawn one frame after Esc in the composer or on a message, and two frames after Esc on the jump control, so this takes a stall of a second or more. In that case both texts still reach the region in order, in separate updates. NVDA and JAWS queue polite changes. If VoiceOver clips the first, the reader still hears the count, which is the newer fact, and the New line shows the same state. Holding the count for another second would make the common case wait for a rare one. |

### Questions for the owner

None.

### Checks for this pass

On `3af1b00c` with a clean tree:

- One throwaway probe in a temporary `chat/live/tests/read_state/probe.rs`, registered temporarily in `chat/live/tests/read_state.rs`, run with `cargo test -p aulora-ui-gpui --locked probe_ -- --nocapture --test-threads=1`. It only prints, so it passed. It pressed Page Up eight times through the mixed history in defect 25 and recorded the scroll offset, the focused row and whether a page was pending after each of six frames.
- Then the probe file was deleted and `chat/live/tests/read_state.rs` was restored with `git checkout`. `git status` was clean afterwards.
- R4, R5, R6 and R8 were read against the code and against GPUI 0.3.0's `ListState` in the Cargo registry. No screen reader was run.
- The full suite and `m0b/provenance.py` were not run, because no Rust file changed. This pass created no files in `/tmp`.

## Resolution of the final council re-check and defect 25, 24 December 2026

The final council re-check (Astra and DeepSeek. Opus approved) and the design-refiner pass above found the items below. This round resolves them. Paths are relative to `rust/` unless they start with `chat/`, which is under `rust/crates/ui-gpui/src/`. Commits: `ba118cb8` (GPUI), `e47540dd` (provenance), `0ca7ed4c` (inputs pin), `a24b916e` (GPUI evidence), `395a774d` (first M0b series), `84b9e276` (a test scope fix), `f8ff2ce8` (second M0b series) and the commit that adds this section.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| M1, setup failures were classified from missing files, and the log was checked one way only | Fixed | `run.py` prints `M0B phase setup`, `gate` and `capture` before each phase starts, and `M0B failure <name>` on failure (`m0b/run.py:253-282`). The committed operator [`m0b/series.sh`](../../rust/m0b/series.sh) logs each end line with exit status, last phase and failure, and the log is committed as `xvfb/<build>/operator.log` for every series. `reconcile` (`m0b/provenance.py:335`) matches the log and the registered attempts both ways by sender, number and outcome (`logged_as`, `:318`). `logged_attempts` (`:278`) requires the plan first, one attempt at a time numbered from 1, and nothing after the final count. Every series after `1dc6de78` must keep its whole log (`UNLOGGED_SERIES`, `:261`). The 9968cb8c first-launch log accounts for its setup failures alone (`SETUP_ONLY_LOGS`, `:271`). `verify_series_history` (`m0b/spans.py:362`) walks each build's span, the current one through HEAD: no commit may remove, renumber, reclassify or edit a committed trial or setup directory, change a committed ledger row or recorded tree, or rewrite the log (`appended`, `:322`). Across all history a setup path holds only `cargo.json`, `failure.txt` and the log (`only_setup_files`, `:355`). `af47d8c4`, which registered the 9968cb8c failures by renumbering before this rule, is exempted by full SHA (`RENUMBERED`, `provenance.py:268`). No existing check was removed. | `test_deleting_and_renumbering_logged_setup_failures_fails` (Astra's case on a copy of the real 9968cb8c series), `test_relabelled_setup_failure_fails`, `test_fabricated_setup_record_fails`, `test_measured_trial_logged_as_complete_cannot_become_setup`, `test_a_whole_log_is_required_from_now_on`, and in scripted repositories `test_moved_measured_trial_fails` (DeepSeek's case), `test_measured_files_on_a_setup_path_fail_even_after_removal`, `test_fabricated_setup_record_inserted_in_history_fails`, `test_edited_setup_record_fails` and the positive control `test_legitimate_append_passes` (`m0b/test_spans.py:217-407`) |
| M2, a hidden timeline's Page Up requested frames forever | Fixed | A timeline records whether a layout drew its rows (`drawn`, `chat/timeline.rs:24`), set by the list's row callback (`chat/channel.rs:238`, `mark_drawn`, `chat/timeline/paging.rs:197`). An estimate clears it (`:160`). `settle_page` (`:171`) advances only after a real layout, so a view behind another tab keeps its Page Up waiting. Frames are requested only from that layout, once per frame. `settle_pages` (`:223`) no longer requests them. | `a_page_up_behind_another_tab_waits_without_frames` (`chat/live/tests/read_state/paging.rs:338`): six hidden frames request nothing and keep the estimate. On return the page lands below where it started, frames stop, and focus is in view. |
| M3, Page Down at the end | Fixed | `height` restores the previous anchor, including the end anchor (`chat/timeline/paging.rs:38-47`), so no caller can leave the list at the start of a measured row. `show_end` (`:100`) scrolls to the end as the final state and focuses the last row. The other callers (`page_below`, `page_above`, `estimate`, `first_in_view`, `settle_page`) each end with their own scroll or measure only, so the restore is the only change they need. | `page_down_at_the_end_stays_at_the_end_on_the_last_row` (`paging.rs:234`): four presses at the end, a step from just above the end, and measuring rows at the end anchor |
| Defect 25, Page Up moved focus twice | Fixed | While a Page Up waits, `page` returns the row that already has focus (`chat/timeline/paging.rs:85`), and a re-estimate moves nothing. `settle_pages` moves focus once when the page lands, with its existing guard. `reader.md` describes the one focus change and Page Down at the end. | `page_up_moves_focus_once_when_the_page_lands` (`paging.rs:269`): 100 rows with every fourth one a paragraph, focus sampled right after each press and after every frame |

Each new test was run with its fix reverted on its own. Rust: with the anchor restore removed, the M3 test fails on the measured-anchor assertion. With the estimate row returned again, the defect 25 test fails on the first press ("moved focus [99, 85, 88]"). With one frame counted as a layout and pending pages requesting frames again, the M2 test fails ("hidden frame 0 requested another", 2). With all three reverted to `4bd3421d`'s implementation, all three fail. The M3 scenario itself does not reproduce through `page()` on GPUI 0.3.0. After `scroll_to_end()`, `top()` returns `(len, 0)`, so `first_in_view` returns the last row without measuring. The four end presses therefore pass on the old code. Only the direct `height` assertion detects the anchor change. Python: with `verify_setup_logs` restored from `4bd3421d`, all five log tests fail. With `verify_series_history` disabled, all four history tests fail. With only the append rule disabled, the moved, inserted and edited tests fail, and the allowlist alone still catches the measured-files test. With only the allowlist disabled, the measured-files test fails. The positive control passes in every variant. On a first try the defect 25 and M3 tests passed on the old code. The first sampled focus only after a frame, and the second relied on the page path. Both were tightened before the revert runs above.

### Evidence

`0ca7ed4c` re-pins the qualification inputs at `ba118cb8` for `reader.md`. `a24b916e` refreshes `gpui.txt` for build and inputs `ba118cb8`: 90 scripted live Design cases, up from 87. Manifest, tab-stop and popup counts are unchanged, and so are `controls.txt` and `focus.txt`. All three offline captures and all eight live captures were regenerated and match the checked-in PNGs byte for byte. No fixture other than `reader.md` changed. Lizard 1.26.1 with Codacy's limits flags nothing. `provenance.py` is 489 NLOC.

### Checks for the resolution

One consolidated pass ran at `a24b916e`, one step after another, reusing the existing build. These pass:

- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- A single `cargo test --workspace --all-targets --locked`, with `M0B_TEST_DATABASE_URL` set to a fresh PostgreSQL 17.11 container: 197 passed, 0 failed and 5 ignored.
- `recovery.py` and `faults.py`, each against its own database in that container. `faults.py` includes `server_retry_interleaving`.
- The M0b unit tests (83), in a temporary Python 3.12.16 virtual environment.
- `test_qualification` (101).
- `qualification_inputs.py --verify` (inputs commit `ba118cb8`) and `baseline.py --verify` (D10 is still `0bd1208d`).
- The M0c tests (15) and `m0c/run.py --verify`.
- `cargo xtask license-drift` (788 packages, 34 component records, 69 asset files, no drift), `cargo deny check licenses`, and the license digest binding.
- Lizard 1.26.1 with Codacy's limits, over the 133 Rust, Python and mockup-test files in Git.
- `bun run docs:check` (106 public guides).

After `395a774d` added the first series, one M0b unit test failed: `test_registered_setup_failures_are_verified` copied only the 9968cb8c records but verified the whole ledger, which now named `a24b916e` and required its log. `84b9e276` scopes it and `test_classification_follows_the_record_location` to the series they copy, with the same checks. That is an `m0b` change, so the series was recorded again. After it, the M0b unit tests (83) pass, Lizard passes on the changed file, and `docs:check` passes (108 public guides). No Rust file changed after the consolidated pass.

### M0b series

The plan was fixed before the first trial and is written at the top of `m0b/series.sh`. Senders alternated from Mira, with three attempts each and up to six for a direction without a clean capture. Every attempt counted, including setup failures. Before each start the operator waited up to 30 minutes for the load to fall to 6.5, and the gate alone decided admission. Before fixing the plan, `series.sh` checked that the staged Xvfb and xkbcomp resolve with their libraries. No launch or container setup failed in either series, and every attempt is registered with its whole operator log.

**`a24b916e` (`395a774d`) has a qualifying pair.**

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | 1 | 3.03 | 116.597165 | 1 / 0 | 0 | 4.33 | Warning |
| Theo | 1 | 3.51 | 119.377847 | 0 / 1 | 0 | 5.07 | Contended |
| Mira | 2 | 4.03 | 125.803921 | 1 / 0 | 0 | 5.01 | Warning |
| Theo | 2 | 3.68 | 115.683672 | 0 / 0 | 0 | 5.14 | Retained |
| Mira | 3 | 3.79 | 132.790868 | 0 / 0 | 0 | 4.76 | Retained |
| Theo | 3 | 3.31 | 201.000163 | 15 / 11 | 0 | 8.61 | Contended |

The median p95 was 125.80 ms for Mira and 119.38 ms for Theo. Mira 3 and Theo 2 became the top-level pair with trees `453dc926` and `713a7acc`, and the `1dc6de78` pair is archived as Mira 4 and Theo 5. Strict verification exited 0 at `395a774d` with and without `--require-retained` ([note](../../rust/evidence/m0b/final-recheck.md)).

**`84b9e276` (`f8ff2ce8`) has no qualifying pair.** The host was busier. Four starts waited 30–60 s for the load, and peak loads reached 9.44.

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | 1 | 3.96 | 169.27669 | 3 / 3 | 0 | 6.09 | Contended |
| Theo | 1 | 5.37 | 160.092572 | 4 / 0 | 0 | 7.31 | Warning |
| Mira | 2 | 5.80 | 201.926674 | 13 / 1 | 0 | 7.96 | Contended |
| Theo | 2 | 4.63 | 152.808755 | 0 / 0 | 0 | 4.68 | Clean |
| Mira | 3 | 4.63 | 193.768638 | 23 / 2 | 0 | 9.44 | Contended |
| Theo | 3 | 5.14 | 129.528761 | 1 / 0 | 0 | 6.08 | Warning |
| Mira | 4 | 5.71 | 148.820623 | 1 / 0 | 0 | 8.35 | Warning |
| Mira | 5 | 5.84 | 195.587512 | 11 / 5 | 0 | 8.11 | Contended |
| Mira | 6 | 5.39 | 189.546531 | 19 / 3 | 0 | 8.50 | Contended |

Mira completed 6 of 6 with no clean capture (median 191.66 ms). Theo completed 3 of 3 with trial 2 clean (median 152.81 ms). The ledger records all nine attempts with no tree, and the `a24b916e` pair stays in the top-level directories as historical captures. The client code is the same on `a24b916e` and `84b9e276`. Only `m0b` tests differ. Strict verification at `f8ff2ce8` exits 0 without `--require-retained` and fails with it ("no qualifying pair for the current build"). The [series note](../../rust/evidence/m0b/scoped-tests.md) has the details. The local Mira diagnostic and the fresh-clone check at the final head are reported with the PR handoff.

## Resolution of the narrow re-check, 25 December 2026

The narrow re-check (Astra and DeepSeek) confirmed that M2–M4 were fixed and reproduced three M0b provenance gaps. This round closes them. No file under `rust/crates` changed. Paths are relative to `rust/`. Commits: `17d219bc` (provenance), `c3cb6184` (M0b series) and the commit that adds this section.

| Item | Status | Change | Regression tests |
|---|---|---|---|
| N1, a timeout after admission could not be registered | Fixed | `logged_as` (`m0b/operator_log.py:56`) no longer treats the failure's name as the phase. The validated gate record decides admission: `gate_admitted` (`m0b/provenance.py:309`) binds `gate.json` to the row's digest and runs `check_gate` (`:365`), which now returns the admission (`verify_gate`, `:223`). A rejection must be logged in the gate phase. Any failure after admission, including a `TimeoutError` from `wait_for` or `drain_screens`, must be logged in the capture phase, with the failure its record names. | `test_a_timeout_after_admission_is_logged_in_the_capture_phase` (`m0b/test_registration.py:64`): `TimeoutError` and `ViewportOverflow` reconcile after admission, and the same record logged at the gate fails. `test_a_gate_rejection_is_logged_in_the_gate_phase` (`:74`): `HostBusy` at the gate still reconciles. The same rejection logged in the capture phase fails, and so does a rejection whose record does not match its failure. |
| N2, a duplicated capture could replace another attempt under an unchanged log | Fixed | `series.sh` logs each attempt's capture digest as it ends (`m0b/series.sh:88`). The digest is `capture_digest` (`m0b/attempts.py:78`), the SHA-256 of the map from each CSV trace and `report.json` to its SHA-256. The map is read from `traces.zip` once archived (`captured`, `:62`). `reconcile` (`m0b/operator_log.py:74`) checks every logged digest against the archived attempt (`:97`) and rejects a capture logged twice in a direction (`:101`). `verify_series` rejects two complete trials in a direction with the same traces and report (`m0b/provenance.py:465`). The `a24b916e` and `84b9e276` logs predate digests. They are accepted without them by blob ID only (`UNDIGESTED_LOGS`, `:277`), and both series are frozen by their spans. Every other whole log must record a digest for each attempt. The log checks moved to `m0b/operator_log.py` to keep `provenance.py` under 500 NLOC. | `test_a_capture_swapped_under_its_log_fails` (`m0b/test_registration.py:110`) replays Astra's swap on a copy of the 84b9e276 series with a digest log. The legitimate series passes. After Mira 3 is replaced with Mira 4 and the ledger is regenerated, so the median moves, verification fails on Mira 3. Logging Mira 4's digest for Mira 3 as well fails as a repeated capture. The original log without digests fails for a new series. `test_a_duplicate_capture_fails` (`:140`): the same swap fails in `verify_series`. |
| N3, pinned pre-span series could be retrofitted | Fixed | `UNSPANNED` (`m0b/provenance.py:283`) pins the SHA-256 of the canonical ledger entry of `10b4e6c8`, `92449f9e`, `311bb211` and `3650b9c8`. `verify_unspanned` (`m0b/spans.py:419`) requires that entry and no `xvfb/<build>` path at HEAD. With full history, once a commit first held the pinned entry or supplemental tree, no commit that is not its ancestor may hold anything else (`kept_since`, `:411`). `verify_series_history` now includes them in the setup-path checks: no commit may ever touch their setup path (`:384`). | `test_a_retrofitted_setup_record_fails` (`m0b/test_registration.py:174`) replays DeepSeek's retrofit in a scripted repository. It adds a setup record, a setup row, a recomputed summary and a forged operator log, with the supplemental tree unchanged. That fails on the ledger pin and on the setup path, at HEAD without history once the entry is restored, and in history once the record is removed again. `test_a_rewritten_pinned_trial_or_entry_fails` (`:208`): a supplemental change that is later restored fails in history, and a changed entry fails at HEAD alone. |

Each new test was run with its fix reverted on its own. With the old `logged_as`, with phase not matched to admission, or with admission not read from the gate record, the N1 tests fail. Without the digest comparison, or the repeated-capture check, the swap test fails. With digests optional for new logs, the swap test and both N1 tests fail. Without the duplicate check in `verify_series`, the duplicate test fails. For N3, each of these fails a test on its own: dropping the ledger pin, the setup-path history check, the HEAD absence check, or the history check of the entry and tree. With all four reverted, both N3 tests fail. On the first try, dropping the ledger pin went undetected because history still caught the retrofit, so a shallow assertion on a changed entry was added. No existing check was removed. The existing operator-log tests now log a digest for each synthetic capture.

On a clone of `c3cb6184` with real data, both attacks fail. DeepSeek's retrofit of `10b4e6c8` fails with "pinned series without a build span changed: 10b4e6c8 setup path". Replacing `17d219bc` Mira 3 with Mira 2 and amending it into the registration commit fails with "capture digest differs from the operator log on mira 3". It still fails with the duplicate check disabled.

### Checks

One consolidated pass ran at `17d219bc`'s tree, one step after another. These pass:

- The M0b unit tests (89), in a temporary Python 3.12.16 virtual environment.
- `test_qualification` (101).
- `qualification_inputs.py --verify` (inputs commit `ba118cb8`), `baseline.py --verify` and `m0c/run.py --verify`.
- Lizard 1.26.1 with Codacy's limits over the 136 Rust, Python and mockup-test files. `provenance.py` is 480 NLOC.
- `bun run docs:check` (108 public guides).

`cargo test` was not run. No Rust code, Cargo input or client file changed. The only changes outside `rust/m0b` are evidence and this note.

### M0b series

The plan in `m0b/series.sh` was fixed before the first trial and is unchanged, apart from the digest on each end line. Before fixing the plan, `series.sh` checked that the staged Xvfb and xkbcomp resolve with their libraries. No launch or container setup failed, and no start waited for the load. All six attempts are registered with their whole operator log and capture digests.

**`17d219bc` (`c3cb6184`) has a qualifying pair.**

| Sender | Trial | Admitted load | Remote p95 (ms) | Warning / contended | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | 1 | 1.49 | 124.9554 | 0 / 0 | 0 | 4.26 | Retained |
| Theo | 1 | 3.52 | 127.643646 | 0 / 0 | 0 | 5.11 | Retained |
| Mira | 2 | 4.49 | 145.067719 | 1 / 0 | 0 | 4.54 | Warning |
| Theo | 2 | 4.16 | 113.770027 | 1 / 1 | 0 | 5.60 | Contended |
| Mira | 3 | 4.38 | 154.252693 | 2 / 0 | 0 | 6.52 | Warning |
| Theo | 3 | 5.25 | 178.104783 | 3 / 8 | 0 | 6.10 | Contended |

The median p95 was 145.07 ms for Mira and 127.64 ms for Theo. Mira 1 and Theo 1 are the top-level pair, with trees `1f70df73` and `411b2354`. The `a24b916e` pair is archived as Mira 3 and Theo 2. Strict verification exits 0 at `c3cb6184` with and without `--require-retained`. The [series note](../../rust/evidence/m0b/capture-digests.md) has the details.

## Mark unread on a message, 23 December 2026

This is the undo for an accidental Esc, deferred from PR #146. 01g's I-10 now states the rule, and its More actions buttons open a one-item menu that moves the New line. Paths are relative to `rust/crates/ui-gpui/src/`.

### What was decided

- **Entry points.** The row's existing More actions button opens an I-4 menu, "Message actions", with one item, Mark unread. Alt+click on a row does it directly. A control in the row keeps its own Alt+click. No control is added to the row and no shortcut is bound.
- **Effect.** The chosen message and every later message from other people become unread, with the New line above the chosen one. Painting reads nothing in that conversation until the reader leaves it and returns, presses Esc or sends, or a snapshot drops every message in the run. Losing window focus is not leaving. Marking another row moves the start.
- **Own messages.** The item is present and disabled, described "Only messages from other people can be marked unread". Alt+click does nothing. Seeded fixture conversations have no read state, so their button is unchanged.
- **A post from another device** ends the mark only if it is newer than the head at the time of marking. A reconnect that replays an older post leaves the mark. A send from this device always ends it.
- **Speech.** The status region says "Marked as unread" once, a frame after the focus move, through the mechanism "Marked as read" uses. A pending arrival count is kept and spoken after it.
- **Read state** stays in memory. There is no persistence, protocol or server change.

### Defects found

| Defect | Resolution | Regression test |
|---|---|---|
| Sending ignored a mark when an earlier send had already read up to the same head, because the read watermark returned early. | A local send has its own path that ends a mark (`Reading::sent`, `chat/live/arrivals.rs`). | `an_own_send_ends_a_mark_at_or_below_the_read_watermark` |
| Up and Down on More actions moved between messages instead of opening the menu. | The row leaves those keys to the menu on that button. | `the_button_toggles_its_menu_and_arrows_open_it` |
| A second click on any menu button reopened its menu, against I-4: the press outside the panel dismissed it before the click. | Every menu button, the message row's included, records where it paints (`Opener`, `overlay.rs`). A press on the open menu's button is left to its click, and the click reads the menu when it happens. | `a_second_click_closes_every_menu`, `a_second_click_closes_the_message_menu_as_it_does_every_menu` |
| Pressing "Add to message" while its menu was open also reached the composer, which took focus out of the menu. | The open menu's button stops the press there, so a drag off it leaves focus in the menu. | `a_second_click_closes_every_menu` |
| A snapshot that dropped every marked message left the mark on, so later messages stayed unread on screen with nothing showing why. | The mark ends with its run (`Reading::retain`), and Esc passes on as usual. | `a_mark_whose_whole_run_is_dropped_ends` |
| A snapshot or denial could remove the row under an open menu. | The menu closes and focus moves to the composer. | `an_open_menu_closes_when_its_row_goes` |
| In 01g, closing the message menu cleared `aria-expanded` first, which hid the strip, so focus fell to the page. | The opener is focused before the menu closes. | `tests/unread.mjs`, "focus returns to the button" |

### Regression tests

`chat/live/tests/read_state/mark.rs` covers the behaviour, `fixtures/controls.txt` lists `liveMessageMenu` and `liveMessageMenuOwn`, `fixtures/focus.txt` ends with the keyboard replay, and `mockups/rust-app/tests/unread.mjs` checks 01g. No screen reader was run: `fixtures/reader.md` has the VoiceOver, NVDA and Orca steps.

Changing `rust/crates` made the recorded M0b series stale. It was recorded again at `33c4896a`, after the council resolution, and at `f7175447`, after a test fix for macOS: see the [first](../../rust/evidence/m0b/mark-unread.md) and [second](../../rust/evidence/m0b/palette-tests.md) series notes.

## Design-refiner pass on Mark unread, 23 December 2026

A pass over `6272b811..cae9ade6`: Mark unread and the menu-button fix that came with it, judged against 01g's I-4, I-10 and I-15, the brief, and the earlier decisions in this file. Paths are relative to `rust/crates/ui-gpui/src/` unless they start with `mockups/` or `rust/`. The decisions listed in [Mark unread on a message](#mark-unread-on-a-message-23-december-2026) are not reopened: no finding below needs a toast, a new colour, a new shortcut or an undo prompt.

### Defects found and left for the next code round

| # | Severity | Where | What happens | Recommended fix | Test |
|---|---|---|---|---|---|
| M1 | Medium (visual, every menu) | `overlay/render.rs:112` (`menu_row` uses `.focus(…)`) | Every GPUI menu draws its 2 px `FOCUS` ring on the focused item however it was opened. On the one-item message menu, a pointer open frames the whole panel in orange: the ring sits 4 px inside the border on the top and bottom and touches it on both sides. 01g shows no ring after a pointer open (Chromium `:focus-visible` is false on the item until a key is pressed; probed), and `control()` already follows that rule after the first refiner pass ("Clicking no longer leaves a ring behind"). Only the menu items were missed. | Change `.focus(` to `.focus_visible(` in `menu_row`, keeping the same inset 2 px `t::FOCUS` shadow. It is shared code, so every menu changes together, which is what 01g does: one `.popover .item` rule for every popover. After a pointer open nothing is ringed until ↑, ↓, Home, End or type-ahead. Then `last_input_was_keyboard` turns true and the ring follows focus. The hover fill (`SURFACE_3`) still shows under the pointer. | In `tests/openers.rs`, open each menu with a click and assert that the focused item has no ring. Press ↓ and assert that the moved-to item has one. For the message menu, use `the_button_toggles_its_menu_and_arrows_open_it` (`chat/live/tests/read_state/mark.rs:296`). |
| M2 | Low (visual) | `overlay/render.rs:84` (`beside_more` reads `row.more.at.get()`), `overlay.rs:191` | `Opener.at` records the box inside the button's 1 px border (`cae9ade6`). `on_opener` dilates it by 1 px, but `beside_more` does not, so the panel's right edge sits 1 px inside "More actions" and its top 3 px below the strip. Measured on `shots/gpui-m0b-message-menu.png`: strip button outer right edge x = 872 and bottom y = 666, panel border x = 679–870 and top y = 669. 01g is flush and 4 px: button 844–872 × 453–481, panel 680–871 from y = 485. Its own test checks exactly this. | Add `Opener::outer(&self) -> Bounds<Pixels>` returning `self.at.get().dilate(px(1.))`, and use it in both `on_opener` and `beside_more`, so the hit test and the placement cannot drift apart again. The values are unchanged: right edges equal and a `s(1)` (4 px) gap, or `s(1)` above the button when the flip applies. | In `mark.rs`, open the menu and assert `menu.right() == outer.right()` and `menu.top() == outer.bottom() + px(4.)`, where `outer` is the dilated box. This is the GPUI copy of the 01g check in `mockups/rust-app/tests/unread.mjs`. |
| M3 | Low (visual, every menu) | `overlay/render.rs:266` (`.py_1()` on the panel), `:109` (`.rounded(s(2))`), `:123` (`.px_4()`), `:197–200` (ruled items), `:31` (account header) | The vertical geometry already matches: both items are 40 px (`s(10)`) inside a 4 px padding, so both panels are 50 px. What differs is the horizontal geometry. GPUI's item spans the panel's full 190 px inner width with an 8 px radius, so the hover fill runs into the border on both sides while leaving 4 px above and below, an uneven inset. 01g insets the item 4 px on every side: 182 × 40 px with `--radius-s` (4 px). Measured: the 01g item is at x = 685, width 182. | On the panel, change `.py_1()` to `.p_1()` (4 px all round). On the item, keep `.w_full()` (it becomes 182 px) and `.h(s(10))`, change `.px_4()` to `.px_3()` so the label stays 16 px from the inner edge (x = 697 in both captures today), and change `.rounded(s(2))` to `.rounded(s(1))`. Keep the inset 2 px ring from M1, which now traces the inset item (182 × 40 px, 4 px radius). Two switcher rows carry a rule today: Join or create a server and Jump to any server or conversation. Drop `.mt_1()` and `.border_t_1()` from both, and draw 01g's `.popover .sep` before each as a sibling: `div().h(px(1.)).my_1().mx(-s(1)).bg(c(t::BORDER))`. The rule stays full-bleed while the rows take the inset. Join becomes a plain `h(s(10))` item, a 49 px step as in 01g (48 px today). The Jump row's height and hover are outside this pass, and `rust/EMBER-LOAM.md` already lists them. Give `account_header` `.mx(-s(1))`, so its rule and its 16 px inset stay where they are. Apply this to every menu, as 01g does. Then remove the sentence "As with the other menus, GPUI's item spans the panel while 01g insets it by 4 px" from `rust/EMBER-LOAM.md`, and the "inset focus ring" clause under Switcher. | In `tests/openers.rs`, for each menu, assert that item 0's bounds are inset `px(4.)` from the panel's inner bounds on the left, right and top. Re-record the switcher and message-menu captures. |
| M4 | Low (spec) | `mockups/rust-app/01g-ember-loam.html:58–63` (Read rule) | The Read rule still says a conversation "is read only while all three hold: it is visible …", with no exception. I-10 now keeps marked messages unread while they are visible. Someone who reads only the Read rule, such as whoever implements Board or GitHub read state, would treat a visible marked message as read. | Add one bullet after the first: "• After Mark unread (I-10), the marked messages stay unread while visible, until the reader leaves the conversation and returns, presses Esc or posts." Update any spec-text check in `mockups/rust-app/tests/01g.test.mjs` that counts the Read rule bullets. | A spec check that the Read rule names I-10's exception. |
| M5 | Low (accessibility) | `rust/crates/ui-gpui/fixtures/reader.md:209` | The Live Mark unread steps name VoiceOver, NVDA and Orca, but not Narrator. The Esc pass (defect 21) found that Narrator and NVDA treat a live-region change that lands with a focus move differently, and Mark unread uses the same after-focus timing. Narrator also speaks a disabled item and its `UIA_FullDescriptionPropertyId` in its own way. | Change the step to "With VoiceOver, NVDA, Narrator and Orca". In the own-message paragraph, add that Narrator must speak "Only messages from other people can be marked unread" after "Mark unread, unavailable" or "dimmed". | None. It is a hardware step. |
| M6 | Low (test gap) | `chat/live/tests/read_state/mark.rs:455` | When the marked row is partly scrolled off the top, `keep_place` holds the text still, so the New line lands above the viewport. The one thing a sighted reader then sees is the jump control appearing with its up chevron ("N new messages. Jump to earlier new messages"). `jump_target` gives `Direction::Up` because `above(index)` holds for the top row with a positive offset. Nothing tests this, so a later change to `above` or `keep_place` could leave this case with no visible feedback at all. | No code change. | At the end of `marking_the_partly_scrolled_top_row_keeps_the_readers_place`, after the first `mark_unread`, assert that `jump_target(DESIGN)` is `Some` with `Direction::Up` and a target equal to `index`. |

### Kept deliberately

| Behaviour | Decision and reasoning |
|---|---|
| A one-item "Message actions" menu | Kept. Slack, Discord and Teams all put Mark unread under the message's More menu, and the decided entry point is the existing button, not a fourth strip control. That menu is where Copy link, Edit and Delete will go, so the shape is right even though it has one item today. The cost is one extra Enter or click. The 192 px width (`s(48)`) leaves room for later labels and is narrower than the other menus (272 and 288 px), as fits a contextual menu. |
| The menu covers its own row's text | Kept. I-10's rule protects text from the strip, which appears on mere hover while someone is reading. The menu appears only on an explicit open, holds focus, and goes away on the next key or click. In 01g, the grouped row's menu (y 519–569) covers the right end of that row's line (text x 396–848, menu from x 680). The name, the start of the text and the row's surface-2 highlight stay visible, so it is clear which message the menu acts on, as with any context menu. When the menu flips above the button, it covers the row above, which is fine. |
| No visible change when the New line is already directly above the chosen row | Kept. The screen already shows the requested state: the line is above that message. On the menu route, the menu closing confirms the choice. The difference shows on leaving: the directory row turns bold, and the line is back on return. The only sighted signal that could appear at once without a new treatment is the selected directory row going from 600 to 700 weight (`navigation.rs:104` and `navigation/directory.rs:77`), which is too subtle to count as feedback and would contradict the rule, kept in `Shell::live_unread` (`chat/live/arrivals.rs`), that a displayed conversation is not shown as unread. A toast was ruled out. Alt+click is the expert route and copies Slack and Discord, where it behaves the same way. |
| The New line above the viewport after marking a row partly scrolled off the top | Kept, with the test in M6. Scrolling to reveal the line would contradict I-10 ("The view moves only to keep the reader's place") and would move a long message the reader was partway through by up to a whole message. The jump control gives a visible cue and a one-step route to the line. |
| "Mark unread" | Kept. Slack and Discord use exactly this label, and it matches the description's "marked unread", so a screen reader user hears the same words twice. |
| "Marked as unread" | Kept. It pairs with the existing "Marked as read", which a screen reader user has already heard from Esc. A status is a sentence, and a menu label is a terse command, so the two can differ by "as". |
| "Only messages from other people can be marked unread" | Kept. It states the rule rather than the refusal, covers pending and failed messages, and uses no "you can't". |
| A disabled item on the reader's own rows | Kept. Leaving it out would leave an empty menu, so the button would have to change role or disappear on own rows only, which would break the strip's fixed three-button layout. Apple HIG and Fluent both disable unavailable menu items rather than hide them, so people learn what a menu holds. In 01g the item is drawn in `--control` (#878791) with no hover fill and a default cursor, and GPUI's `unavailable` matches. A sighted reader gets no written reason, but the row is visibly their own (in 01g its strip shows Edit message), so the reason is clear. |
| Alt+click with no visible hint | Kept. The menu is the taught route, and Alt+click is an accelerator for people who know it from Slack and Discord. A hint in the menu item would be wrong on the Linux desktops below. When Settings ▸ Keyboard shortcuts exists, list it there as a fixed pointer gesture. |
| Alt+click across platforms | Kept. **Windows:** no system meaning. GPUI answers every `WM_SYSKEYUP` itself (`gpui_platform_windows-0.3.0/src/events.rs:415–425`), so releasing Alt after the click never reaches `DefWindowProc` and never enters window-menu mode. AltGr arrives as Ctrl+Alt and fails `e.modifiers == Modifiers::alt()` (`chat/live/mark.rs:111`), so it marks nothing. **macOS:** Option-click on non-text content has no system meaning. Option-drag selects a rectangle in text views, but message text is not selectable and the mark happens only on a press and release on the same row. **Linux:** Xfce, MATE, Cinnamon, LXQt with Openbox, and KDE Plasma 5 take Alt+press for moving the window, so the app never sees it. GNOME (Mutter) and Plasma 6 use Super. `rust/EMBER-LOAM.md` and `fixtures/reader.md` already record the menu as the remaining route. **In Aulora:** the palette ignores Alt-click (I-6), tabs and the rail use Mod and Shift clicks (I-8), and Alt+click on a row control keeps that control's behaviour (`alt_click_on_a_control_keeps_that_control`). |
| Tab order and focus return | Kept. More actions keeps its place after the row (`fixtures/focus.txt`: Shift+Tab from the composer, Enter, Enter, back to More actions). Activating the item returns focus to the button (I-4). An Esc after that marks the conversation read, as Esc does on any message control. That ends the mark, but it takes a second, separate press, and one Esc never does both (in 01g, the first Esc only closed the menu; probed). After Alt+click, focus is on the row, and the row's name now starts "New messages.", which repeats the confirmation. A menu whose row disappears sends focus to the composer, as R4 decided. |
| Announcement timing | Kept. "Marked as unread" is spoken one frame after the frame that draws the focus move (`confirm_after_focus`), the timing that defect 21 settled for Esc on the jump control. A pending arrival count waits and speaks afterwards (`a_pending_arrival_batch_speaks_after_the_confirmation`). |
| Narrow panes, the bottom edge and the reader's own row in 01g | Kept. In a 400 px Chat pane the menu stays right-aligned to the button (272–464, button right edge 464) and inside the pane. The left clamp of 8 px (`s(2)`) is never reached. On the last row (Nina Vale) the menu ends at y = 810, over the top of the composer, and never needs the flip in a 900 px window. Covering the composer briefly is fine for a transient menu. On Eli's own row the item is disabled, and Alt+click marks nothing (probed). The suite already checks that Enter and Space leave the menu open. |

### Questions for the owner

1. **Should 01g's menu focus ring move inside the item?** 01g draws the global `:focus-visible` outline (2 px, offset 2 px) around `.popover .item`. With the 4 px inset, that ring traces the panel's inner edge, so on a one-item menu the grey border and the orange ring read as a single 3 px orange frame around the whole menu (`shots/01g-message-menu.png`: ring at x = 681–682 against the border at 680). In GPUI, an outset ring would also be partly covered by a hovered neighbour, because a later sibling paints over an earlier one's shadow. *Recommendation:* add `.popover .item:focus-visible { outline-offset: -2px; }` to 01g, the same treatment `.message:focus-visible` already uses for stacked rows. GPUI then keeps its inset 2 px `FOCUS` ring on the inset item from M3, and the two agree. If you'd rather keep 01g's outset ring, GPUI should draw `[(4 px, FOCUS), (2 px, SURFACE_2)]` box shadows on the inset item, and `rust/EMBER-LOAM.md` should record that a hovered neighbour covers the ring's bottom edge.

   **Decided 23 December 2026: yes.** 01g's menu item ring moves inside the item (`31f707e7`), and GPUI keeps its inset ring.

### Checks for this pass

On `cae9ade6` with a clean tree:

- `shots/gpui-m0b-message-menu.png` and `shots/01g-message-menu.png` were measured pixel by pixel by drawing them to a canvas in headless Chromium 1255 and logging every colour change along the rows and columns through the strip, the panel and the ring. The figures are in M2, M3 and owner question 1.
- 01g was driven with playwright-core 1.64.1 and Chromium 1255: a pointer open (no ring, and `:focus-visible` false on the item), then ↓ (ring, `solid 2px` with a 2 px offset), Esc twice, a keyboard open on Eli's own row (disabled, `rgb(135, 135, 145)`, with the description, no hover fill and a default cursor), Alt+click on the own row (nothing), a pointer open and keyboard activation on Theo's grouped row (the line moves and the row becomes a head row), a 400 px Chat pane made with the divider, the last row, and Alt+click on Mira's row partly scrolled off the top. In 01g the row moved 17 px down because the log was already at its maximum scroll, and the line ended at y = −33. 01g draws no jump control, so the GPUI cue in M6 has no 01g counterpart. One browser was open at a time, and each was closed.
- These were read against the code: `chat/live/{mark,arrivals,jump}.rs`, `overlay.rs`, `overlay/render.rs`, `chat.rs`, `navigation/directory.rs`, the three fixtures, and GPUI 0.3.0's `focus_visible` condition (`gpui-0.3.0/src/elements/div.rs:3553–3557`) and Windows `WM_SYSKEYUP` handling in the Cargo registry.
- No cargo build, test or M0b series was run, and no screen reader was used. Narrator, NVDA, VoiceOver and Orca speech, a real Linux window manager's Alt grab, and a physical Mac's Option-click are unverified. Scratch files were kept in one `mktemp -d` directory, which was removed afterwards.

### Resolution

Code and tests are in `6a242c4e`; 01g, its checks, the reader-facing notes and the captures are in `31f707e7`.

| # | Resolution | Tests |
|---|---|---|
| M1 | Fixed: `menu_row` uses `focus_visible`. | `a_second_click_closes_every_menu` and `a_second_click_closes_the_message_menu_as_it_does_every_menu` (`check_rings`, `tests/openers.rs`) |
| M2 | Fixed: `Opener::outer()` serves placement and the press test. | `the_message_menu_sits_flush_with_its_button`, `the_message_menu_flips_above_a_button_at_the_bottom_edge` |
| M3 | Fixed in every menu. The Jump row keeps its 44 px height and square corners, as the finding left them, so the switcher ends about 8 px below 01g's. | `every_menu_insets_its_items_by_four_pixels`, `switcher_rules_cross_the_panel_between_inset_rows`, `the_message_menu_sits_flush_with_its_button` |
| M4 | Fixed in 01g's Read rule. | `tests/unread.mjs`, "the Read rule names Mark unread's exception" |
| M5 | Narrator added to `fixtures/reader.md`. | Hardware step, not run |
| M6 | Covered. | `marking_the_partly_scrolled_top_row_keeps_the_readers_place` |
| Owner question | Yes: ring inside the item. | `tests/unread.mjs`, "a pointer open rings no item" and "the first arrow key rings it, inside the item" |

`choose` (`overlay.rs`) is back under `main`'s complexity: its modifier guard is `item_ignores`. No screen reader was run.

## Council resolution, 23 December 2026

The council reviewed `6272b811..b76d6475` by reading the code. Opus and DeepSeek approved and Astra blocked. Every behaviour finding was first reproduced by a failing test. `59f5cc07` then moved the reading state and the status speech out of `chat/live/arrivals.rs` into `reading.rs` and `status.rs`. No screen reader was run.

A re-check of `b76d6475..377dc396` found the remaining cases recorded under findings 3, 5 and 10 below. Each was reproduced by a failing test before it was fixed.

| Finding | Raised by | Outcome | Commit | Test |
|---|---|---|---|---|
| 1 Message menu stranded after its button left the view | Astra, Opus | Reproduced (scroll, resize, followed arrivals, clipped press). Openers record their visible box. A check painted after the rows closes the menu and focuses the composer. | `3516673e` | `read_state/stranded.rs`, the first four tests |
| 2 Jump stuck inside a marked run | Astra | Reproduced. While a mark holds the control walks down the run, then offers its start. This replaces the Up-only case recorded for M6. The first rule, to the next row starting below the view, skipped a row cut off at the bottom edge and the rest of a tall one. It now lands on the first unread row reaching below the view, and pages through one already at the top. | `3516673e`, `eab42935` | `the_control_walks_down_a_marked_run_and_then_offers_its_start`, `a_tall_last_unread_row_is_reached_at_the_end`, `a_row_cut_off_at_the_bottom_edge_is_the_next_stop`, `every_part_of_a_tall_middle_row_is_shown_before_moving_on`, `a_partly_scrolled_mark_with_nothing_unread_below_is_offered_upward`, `marking_the_partly_scrolled_top_row_keeps_the_readers_place` |
| 3 Undrawn arrival count lost | Astra, DeepSeek | Reproduced. A count no frame drew waits and follows the confirmation. Esc on the jump control still drops it. The re-check found that the waiting count also ended the next batch early. A finished count is now kept apart from the running batch, and only a frame writes it to the region. | `3516673e`, `df9bc459` | `a_count_no_frame_drew_is_spoken_after_the_confirmation`, `a_pending_arrival_batch_speaks_after_the_confirmation`, `escape_on_the_jump_control_still_drops_an_undrawn_count`, `an_undrawn_count_does_not_end_the_next_batch_early`, `a_snapshot_trims_a_count_that_is_still_waiting` |
| 4 Confirmation in the same update as a focus move | Astra (Opus judged the timing sound) | Reproduced. Focus recovery runs first, and speech waits for a frame in which focus stays put. | `3516673e` | `a_focus_move_in_the_confirmation_frame_defers_the_confirmation` |
| 5 Leaked Alt press | Astra, Opus, DeepSeek | Reproduced. Cleared on any new press, deactivation, leaving and purge. The re-check found that a press on an occluding element, such as the split divider or a menu panel, did not clear it. A window listener in the capture phase now sees every press. | `3516673e`, `df9bc459` | `an_interrupted_alt_press_marks_nothing`, `purging_forgets_an_alt_press`, `a_press_on_an_occluding_element_ends_a_lost_alt_press` |
| 6 A late save ended a newer mark | DeepSeek | Reproduced. A save ends only a mark that existed at submission, and otherwise only moves the watermark. | `3516673e` | `a_save_that_finishes_late_leaves_a_newer_mark` |
| 7 A restored row inside a marked run was not unread | Opus | Reproduced. It rejoins the run. | `3516673e` | `a_row_a_snapshot_restores_inside_the_run_joins_it` |
| 8 Accessibility focus left a menu open | Astra | Reproduced. A menu whose focus moved elsewhere is dismissed without taking focus back. | `3516673e` | `focus_moved_out_of_a_menu_dismisses_it_and_stays_there`, `check_focus_leaving` in `tests/openers.rs` |
| 9 Enter on "Add to message" sent the draft | Astra | Reproduced. Enter sends only while the editor has focus. | `3516673e` | `enter_on_a_composer_button_does_not_send_the_draft` |
| 10 Arrivals behind the palette were read | Astra | Reproduced. A covered conversation counts as an unfocused one, and a mark stays. The re-check found that a burst polled before the palette's first frame was followed without a hold. Opening and closing now take effect at once, and the hold is released by the first readable frame. | `3516673e`, `df9bc459` | `arrivals_behind_the_palette_are_not_read`, `the_palette_does_not_end_a_mark`, `a_burst_polled_as_the_palette_opens_is_held`, `a_burst_polled_as_the_palette_closes_arrives_in_a_readable_view`, `closing_the_palette_keeps_what_it_held_on_screen`, `a_palette_closed_before_any_frame_still_releases_the_hold` |
| 11 Jump row height | Council | 36 px, as in 01g. The switcher panel now ends where 01g's does. | `3516673e`, `bf3b7722` | `switcher_rules_cross_the_panel_between_inset_rows` |
| 12 Read rule bullet | Council | Names a run that is no longer loaded. | `bf3b7722` | `tests/unread.mjs`, "the Read rule names Mark unread's exception" |
| 13 README jump control | Council | Describes the current control. | `bf3b7722` | None, prose |
| 14 Audit references | Council | `Shell::live_unread`, and the Edit message remark is 01g's. | `bf3b7722` | None, prose |
| 15 Ring test matched any item | Council | The ring must be on the focused item's bounds. | `3516673e` | `check_rings` in `tests/openers.rs` |

## Native chat cleanup, 25 December 2026

In the Rust preview the rail owns the call timer and Leave call button.
The channel banner names the participants. Search stays in the title bar
and Jump. The directory and chat header omit inactive controls, and the
composer drops unused formatting, mention and emoji buttons. The field
shows “Message” and keeps the conversation name for screen readers.

On phones the conversation list shows a draft or the latest message.
A direct message from the person named in the title omits the repeated
author. Each screen explains offline delivery once.

## Editing offline messages, 26 December 2026

The native previews offer Edit only on messages sent locally. The sample
history includes messages from the preview user's own character, so the
author's name alone cannot determine which rows show Edit. Save changes
the existing row. Cancel leaves its text alone. Both keep the ordinary
draft and any pending reply separate from the edit.

Existing quotes keep the excerpt they captured. To check this, start a
reply to a local message, type a draft, then edit the original. Check the
updated message, the original excerpt in the reply preview and the draft
before sending. Repeat with Cancel and with a blank replacement.
