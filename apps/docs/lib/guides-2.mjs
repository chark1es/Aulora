// The guides for Aulora 2.0, in `content-2/`. Until its release nothing of them may be on the
// website: the build leaves them out, unless `AULORA_DOCS_2=1` is set. The README says how to
// turn them on for good.

export const GROUPS_2 = [
  {
    label: "For everyone",
    pages: [
      { file: "index.md", label: "Overview" },
      { file: "first-steps.md", label: "First steps" },
      { file: "conversations.md", label: "Conversations" },
      { file: "calls.md", label: "Calls" },
      { file: "meetings.md", label: "Meetings" },
      { file: "boards.md", label: "Boards" },
      { file: "notes.md", label: "Notes" },
      { file: "files.md", label: "Files and Google Drive" },
      { file: "notifications.md", label: "Notifications" },
      { file: "phones.md", label: "On a phone" },
      { file: "keyboard.md", label: "Keyboard and screen reader" },
    ],
  },
  {
    label: "Run a server",
    pages: [
      { file: "install.md", label: "Install a server" },
      { file: "update.md", label: "Update, and go back" },
      { file: "backup.md", label: "Backups" },
      { file: "connect.md", label: "Google and GitHub" },
      { file: "push.md", label: "Notifications for phones" },
    ],
  },
];

/** Whether this build has the guides of 2.0 in it. */
export function publishes2(env) {
  return env.AULORA_DOCS_2 === "1";
}
