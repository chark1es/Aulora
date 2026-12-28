import { describe, expect, it } from "vitest";
import { utf8Decode, utf8Encode } from "../src/binary";
import {
  crc32,
  createRecoveryArchive,
  type RecoveryAccount,
  recoveryDraft,
  recoveryFileName,
  recoverySend,
  recoverySnapshot,
} from "../src/recovery/index";

/** Reads a stored ZIP through its central directory, checking every checksum. */
function unzip(bytes: Uint8Array): Map<string, Uint8Array> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const end = bytes.length - 22;
  expect(view.getUint32(end, true)).toBe(0x06054b50);
  const files = new Map<string, Uint8Array>();
  let at = view.getUint32(end + 16, true);
  for (let index = 0; index < view.getUint16(end + 10, true); index++) {
    expect(view.getUint32(at, true)).toBe(0x02014b50);
    const size = view.getUint32(at + 24, true);
    const nameLength = view.getUint16(at + 28, true);
    const local = view.getUint32(at + 42, true);
    expect(view.getUint32(local, true)).toBe(0x04034b50);
    const start = local + 30 + nameLength;
    const content = bytes.slice(start, start + size);
    expect(crc32(content)).toBe(view.getUint32(at + 16, true));
    files.set(utf8Decode(bytes.slice(at + 46, at + 46 + nameLength)), content);
    at += 46 + nameLength;
  }
  return files;
}

const QUEUED = {
  id: "send-1",
  channelId: "general",
  text: "Did this arrive? ✓",
  mentionUserIds: [],
  createdAt: 1000,
  attempts: 0,
  nextAttemptAt: 0,
  status: "pending",
  attachments: [
    {
      fileId: "file-1",
      name: "plan.pdf",
      mime: "application/pdf",
      size: 3,
      url: "https://x/?token=t",
    },
    { fileId: "file-2", name: "../../photo.jpg", mime: "image/jpeg", size: 5 },
  ],
  token: "synthetic-secret",
};

function send(changes: object = {}) {
  const item = recoverySend({ ...QUEUED, ...changes });
  if (item === null) throw new Error("expected an item");
  return item;
}

describe("recovery items", () => {
  it("treats every unanswered send as uncertain and only refusals as rejected", () => {
    expect(send().state).toBe("uncertain");
    expect(send({ status: "sending", attempts: 2 }).state).toBe("uncertain");
    expect(send({ status: "failed", attempts: 5 }).state).toBe("uncertain");
    expect(send({ status: "failed", attempts: 1 }).state).toBe("rejected");
  });

  it("skips malformed and empty entries", () => {
    expect(recoverySend(null)).toBeNull();
    expect(recoverySend({ text: "no id" })).toBeNull();
    expect(recoverySend({ id: "x", text: "  " })).toBeNull();
  });

  it("reads a thread draft key", () => {
    expect(recoveryDraft("thread:root", "hi")).toMatchObject({
      channelId: null,
      threadRootId: "root",
      state: "draft",
    });
    expect(recoveryDraft("general", "hi")).toMatchObject({ channelId: "general" });
  });
});

describe("recovery archive", () => {
  const account: RecoveryAccount = {
    server: "https://chat.example.com",
    userId: "alice",
    items: [send(), recoveryDraft("general", "A draft")],
  };

  async function archive(input: Partial<Parameters<typeof createRecoveryArchive>[0]> = {}) {
    const result = await createRecoveryArchive({
      account,
      workspace: "Acme",
      client: { platform: "web", version: "1.9.1" },
      now: new Date(2026, 11, 28, 12),
      ...input,
    });
    const files = unzip(result.bytes);
    const text = (name: string) => utf8Decode(files.get(name) ?? new Uint8Array());
    return { result, files, text, manifest: JSON.parse(text("manifest.json")) };
  }

  it("names missing files and uncertain sends", async () => {
    const { result, text, manifest } = await archive({
      readAttachment: async (file) => (file.fileId === "file-2" ? utf8Encode("photo") : null),
    });
    expect(result.name).toBe("aulora-recovery-2026-12-28.zip");
    expect(result.missingFiles).toBe(1);
    expect(manifest).toMatchObject({
      format: "aulora-recovery",
      version: 1,
      scope: "account",
      workspace: "Acme",
      counts: { drafts: 1, uncertainSends: 1, rejectedSends: 0, missingFiles: 1 },
    });
    expect(manifest.items[0].attachments).toEqual([
      expect.objectContaining({ name: "plan.pdf", status: "missing", path: null }),
      expect.objectContaining({ status: "included", path: "attachments/1-_.._photo.jpg" }),
    ]);
    expect(text("messages.txt")).toContain("Missing file: plan.pdf");
    expect(text("messages.txt")).toContain("It may already have been delivered");
    expect(text("messages.txt")).toContain("Did this arrive? ✓");
    expect(text("README.txt")).toContain("It is private");
  });

  it("exports the text when a local file cannot be read", async () => {
    const { result } = await archive({ readAttachment: () => Promise.reject(new Error("gone")) });
    expect(result.missingFiles).toBe(2);
  });

  it("never carries a credential or a signed address", async () => {
    const { files } = await archive();
    const everything = [...files.values()].map(utf8Decode).join("\n");
    expect(everything).not.toContain("synthetic-secret");
    expect(everything).not.toContain("token=");
    expect(recoverySnapshot([account])).not.toContain("synthetic-secret");
  });

  it("marks legacy data as unassigned", async () => {
    const { manifest } = await archive({
      account: { server: null, userId: null, items: [recoveryDraft(null, "old")] },
      workspace: null,
    });
    expect(manifest).toMatchObject({ scope: "unassigned", userId: null, server: null });
  });

  it("keeps the standard CRC and pads the date", () => {
    expect(crc32(utf8Encode("123456789"))).toBe(0xcbf43926);
    expect(recoveryFileName(new Date(2027, 0, 5))).toBe("aulora-recovery-2027-01-05.zip");
  });
});
