import { NOTE_MAX_NOTES } from "@aulora/core";
import { describe, expect, it } from "vitest";
import { api } from "../convex/_generated/api";
import { setupNotes } from "./notes-helpers";

describe("Notes library previews", () => {
  it("bounds the preview payload at the workspace limit", async () => {
    const { t, alice } = await setupNotes();
    const line = "🚀".repeat(120);
    await t.run(async (ctx) => {
      for (let i = 0; i < NOTE_MAX_NOTES; i += 1) {
        await ctx.db.insert("notePages", {
          tagIds: [],
          creatorId: "alice",
          lastEditorId: "alice",
          archived: false,
          createdAt: i,
          revision: 0,
          titleCiphertext: `Note ${i}`,
          bodyCiphertext: `${line}\nAdditional details`,
          updatedAt: i,
        });
      }
    });
    const { notes } = await alice.query(api.workspaceNotes.overview);
    expect(notes).toHaveLength(NOTE_MAX_NOTES);
    const previews = notes.map((note) => note.preview).join("");
    expect(new TextEncoder().encode(previews).byteLength).toBe(NOTE_MAX_NOTES * (95 * 4 + 3));
  });

  it("returns a bounded first line, refreshes after an edit and omits empty previews", async () => {
    const { alice, bob } = await setupNotes();
    const noteId = await alice.mutation(api.workspaceNotes.createNote, {
      title: "Launch",
      body: "\n## Plan for Friday\nMore details below",
    });
    const first = async () => (await bob.query(api.workspaceNotes.overview)).notes[0];
    expect(await first()).toMatchObject({ preview: "Plan for Friday" });
    expect(await first()).not.toHaveProperty("body");
    const update = (body: string, revision: number) =>
      alice.mutation(api.workspaceNotes.updateNote, {
        noteId,
        revision,
        title: "Launch",
        tagIds: [],
        body,
      });
    await update("🚀".repeat(120), 0);
    expect((await first())?.preview).toBe(`${"🚀".repeat(95)}…`);
    await update("", 1);
    expect(await first()).not.toHaveProperty("preview");
  });
});
