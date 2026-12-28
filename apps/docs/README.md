# @aulora/docs

The Aulora website: a landing page and the documentation, built into static
files in `dist/` with no dependencies of its own.

```sh
bun run --cwd apps/docs build   # write dist/
bun run --cwd apps/docs dev     # build and serve on http://localhost:4173
bun run --cwd apps/docs test    # node:test the markdown renderer and token reader
```

## Layout

| Output | Source |
| --- | --- |
| `dist/index.html` | `landing/index.html`, the home page |
| `dist/how-it-works.html`, `install.html`, `pricing.html` | The other marketing pages in `landing/` |
| `dist/docs/*.html` | `content/*.md`, the documentation (plus the generated environment reference) |
| `dist/docs/legal/` | `LICENSE`, `NOTICE`, `COMMERCIAL.md`, `CLA.md`, `THIRD_PARTY_NOTICES.md` from the repository root |
| `dist/search-index.json` | Built from every documentation page for the search palette |
| `dist/tokens.css` | Generated from `packages/tokens/src/colors.ts` |
| `dist/*.css`, `dist/*.js` | `static/` |

## Theme

The site uses the app's own design system, so it can't drift from the clients:

- `tokens.css` is generated from the `@aulora/tokens` light and dark palettes.
  The site follows the system appearance and has no appearance switch of its
  own. It also responds to Increase Contrast and Reduce Transparency.
- Ember marks what you can click. In dark mode, `site.css` derives a darker
  button fill and a lighter link color from the token so both clear 4.5:1.
- Icons come from `packages/tokens/src/icons.ts` (Material Symbols Rounded,
  the same glyphs as `@aulora/ui-web`).
- Avatars in the landing page are rendered with Blobatar, resolved from
  `packages/avatars`, from the seeds the app's `/__preview` demo uses.
- The docs are a reading page, not an app window: a centred table of
  contents, a breadcrumb and large title, the opening paragraph as a summary,
  and blockquotes rendered as notes.

## Guides for Aulora 2.0

They are in `content-2/`, and `lib/guides-2.mjs` lists them. **Until 2.0 is released they
aren't on the website:** a normal build doesn't read them, and what it writes is the same
as without them. They are built only with

```sh
AULORA_DOCS_2=1 bun run --cwd apps/docs build
```

Then they are in `dist/docs/2/`, in the search, and both versions lead to each other in the
list of pages.

**At the release,** let `publishes2` in `lib/guides-2.mjs` return `true`, and change its test.
Everything else stays as it is, so the guides of 1.x go on where they are.

| Guide | For | |
| --- | --- | --- |
| Overview, First steps, Conversations, Calls, Meetings, Boards | Everyone | Written |
| Notes | Everyone | Planned: folders, tags, history, two people at once |
| Files and Google Drive | Everyone | Planned: who can read what, versions, editing, linking to Drive |
| Notifications and quiet times | Everyone | Planned: what tells you, "For you", quiet hours, a closed browser |
| On a phone | Everyone | Planned: what is different there, calls in the background, battery |
| Keyboard and screen reader | Everyone | Planned: shortcuts of the browser and the desktop app, what is read out |
| Install a server | Operators | Planned |
| Update, and go back | Operators | Planned |
| Backups, and restoring one | Operators | Planned |
| Move from Aulora 1 | Operators | Planned, with a part for everyone else |
| Google and GitHub | Operators | Planned |
| Notifications for phones | Operators | Planned |

How they are written:

- Only what the code does. What isn't in 2.0 yet is left out, and not promised.
- In the words of the app, in bold where it is a button.
- Short, with "If it doesn't work" at the end. The test asks for it.
- A list item is one line, however long, because the renderer ends it there.

## Editing

- Docs pages live in `content/*.md`. Their order, labels, and sidebar groups
  are declared in `scripts/build.mjs` (`GROUPS`).
- `lib/markdown.mjs` supports headings, paragraphs, fenced code, lists,
  blockquotes, tables, horizontal rules and inline code/bold/italic/links. Raw
  HTML is escaped. Relative `*.md` links are rewritten to clean, extensionless
  URLs (`privacy.md` → `privacy`). The generated files keep the `.html`
  extension, so old `*.html` links still work; GitHub Pages serves the clean
  URL from the same file.
- Marketing pages live in `landing/`. The build fills these placeholders:
  `{{icon:name}}` for a token icon, `{{avatar:seed}}` for a person,
  `{{server:seed}}` for a workspace, and `{{head}}`, `{{header}}`, and
  `{{footer}}` for the shared chrome.
- `static/site.css` holds the shared chrome, `static/docs.css` the docs, and
  `static/landing.css` the landing page. Use the token variables (`--accent`,
  `--surface-2`, …) rather than hex values.
- The header carries a search palette (`static/search.js`) backed by
  `dist/search-index.json`, which `lib/search-index.mjs` builds from every
  documentation page at build time.
- The Environment variables page is generated at build time from the server's
  environment catalog (`packages/convex/convex/lib/envCatalog*.ts`) by
  `lib/env-catalog.mjs` and `lib/env-reference.mjs`, plus the hand-maintained
  extras in `lib/env-reference-extras.mjs`. Do not edit it by hand; add new
  catalog entries and they appear automatically. `lib/env-reference.test.mjs`
  fails if a catalog key is missing from the page.

Every link in `dist/` is relative, so the site can be served from any static
file server or subdirectory. `bun run docs:check` verifies every generated
link and anchor.
