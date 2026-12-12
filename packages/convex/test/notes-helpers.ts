import { Permission } from "@aulora/core";
import { api } from "../convex/_generated/api";
import { newTest, seedWorkspace } from "./helpers";

export const NOTES_PERMISSIONS =
  Permission.ViewNotes | Permission.CreateNotes | Permission.EditNotes | Permission.DeleteNotes;

export async function setupNotes() {
  const t = newTest();
  await seedWorkspace(t, {
    everyonePermissions: NOTES_PERMISSIONS,
    members: [{ userId: "alice" }, { userId: "bob" }],
  });
  const owner = t.withIdentity({ subject: "owner-1" });
  await owner.mutation(api.workspaceNotes.setEnabled, { enabled: true });
  const alice = t.withIdentity({ subject: "alice" });
  const bob = t.withIdentity({ subject: "bob" });
  return { t, owner, alice, bob };
}
