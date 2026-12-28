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
    ],
  },
];

/** Whether this build has the guides of 2.0 in it. */
export function publishes2(env) {
  return env.AULORA_DOCS_2 === "1";
}
