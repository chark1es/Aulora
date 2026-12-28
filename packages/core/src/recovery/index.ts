/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
/**
 * Recovery of unsent work before a client is replaced by 2.0.
 *
 * Everything here reads what is already on the device. Nothing is sent, and no
 * credential is ever part of an archive: items are rebuilt from named fields.
 * `docs/rust-redesign/client-handoff.md` documents both file formats.
 */
import { utf8Encode } from "../binary";
import type { OutboxItem } from "../outbox";
import { createZip, type ZipEntry } from "./zip";

export { crc32, createZip, type ZipEntry } from "./zip";

export const RECOVERY_VERSION = 1;

/**
 * - `draft`: never submitted.
 * - `uncertain`: submitted without an answer. The server may have accepted it.
 * - `rejected`: the server refused it.
 */
export type RecoveryState = "draft" | "uncertain" | "rejected";

export interface RecoveryAttachment {
  readonly fileId: string;
  readonly name: string;
  readonly mime: string;
  readonly size: number;
}

export interface RecoveryItem {
  readonly id: string;
  readonly state: RecoveryState;
  readonly text: string;
  readonly channelId: string | null;
  readonly threadRootId: string | null;
  readonly replyToId: string | null;
  readonly createdAt: number | null;
  readonly failureReason: string | null;
  readonly attachments: readonly RecoveryAttachment[];
}

/** One account's unsent work. `server` and `userId` are null for legacy data. */
export interface RecoveryAccount {
  readonly server: string | null;
  readonly userId: string | null;
  readonly items: readonly RecoveryItem[];
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function text(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

function recoveryAttachment(value: unknown): RecoveryAttachment | null {
  const source = record(value);
  const fileId = text(source?.fileId);
  if (source === null || fileId === null) return null;
  return {
    fileId,
    name: text(source.name) ?? "attachment",
    mime: text(source.mime) ?? "application/octet-stream",
    size: typeof source.size === "number" ? source.size : 0,
  };
}

/** Attempts after which the queue parks an item whose sends all went unanswered. */
const UNANSWERED_ATTEMPTS = 5;

/**
 * A queued send. An item enters the queue after a send that got no answer, so it
 * is uncertain even with no recorded attempt. Only an early permanent failure is
 * a definite refusal.
 */
export function recoverySend(value: unknown): RecoveryItem | null {
  const item = record(value) as Partial<Record<keyof OutboxItem, unknown>> | null;
  const id = text(item?.id);
  if (item === null || id === null) return null;
  const attachments = (Array.isArray(item.attachments) ? item.attachments : [])
    .map(recoveryAttachment)
    .filter((attachment): attachment is RecoveryAttachment => attachment !== null);
  const body = typeof item.text === "string" ? item.text : "";
  if (body.trim().length === 0 && attachments.length === 0) return null;
  const attempts = typeof item.attempts === "number" ? item.attempts : 0;
  return {
    id,
    state: item.status === "failed" && attempts < UNANSWERED_ATTEMPTS ? "rejected" : "uncertain",
    text: body,
    channelId: text(item.channelId),
    threadRootId: text(item.threadRootId),
    replyToId: text(item.replyToId),
    createdAt: typeof item.createdAt === "number" ? item.createdAt : null,
    failureReason: text(item.failureReason),
    attachments,
  };
}

/** A composer draft. Its key is a channel id or `thread:<root message id>`. */
export function recoveryDraft(key: string | null, body: string): RecoveryItem {
  const thread = key?.startsWith("thread:") === true ? key.slice("thread:".length) : null;
  return {
    id: `draft:${key ?? "legacy"}`,
    state: "draft",
    text: body,
    channelId: thread === null ? key : null,
    threadRootId: thread,
    replyToId: null,
    createdAt: null,
    failureReason: null,
    attachments: [],
  };
}

/** The app-private copy native clients keep for 2.0 to read offline. */
export function recoverySnapshot(accounts: readonly RecoveryAccount[]): string {
  return JSON.stringify({
    format: "aulora-recovery-snapshot",
    version: RECOVERY_VERSION,
    accounts,
  });
}

export interface RecoveryArchiveInput {
  readonly account: RecoveryAccount;
  /** The saved workspace name, when the account's server is still known. */
  readonly workspace: string | null;
  readonly client: { readonly platform: string; readonly version: string };
  /** Returns the bytes of an attachment kept on this device, or null. */
  readonly readAttachment?: (_attachment: RecoveryAttachment) => Promise<Uint8Array | null>;
  readonly now?: Date;
}

export interface RecoveryArchive {
  readonly name: string;
  readonly bytes: Uint8Array;
  readonly missingFiles: number;
}

/** `aulora-recovery-<date>.zip`, with the local calendar date. */
export function recoveryFileName(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `aulora-recovery-${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}.zip`;
}

/** A readable, unique path: the name comes from another person's file. */
function attachmentPath(index: number, name: string): string {
  const safe = name.replace(/[^\p{L}\p{N} ._-]/gu, "_").replace(/^[. ]+/, "");
  return `attachments/${index}-${safe.slice(-120) || "attachment"}`;
}

const STATE_LABELS: Record<RecoveryState, string> = {
  draft: "Draft, never sent",
  uncertain: "Not confirmed. It may already have been delivered",
  rejected: "Refused by the server",
};

const README = `Aulora recovery archive

This archive holds unsent messages and drafts from one device. It is private:
anyone who opens it can read them. It contains no password or sign-in token.

messages.txt   the text, to read or copy
manifest.json  the same items for software to read
attachments/   files that were still on this device

Nothing here was sent, and Aulora never sends it for you. A message marked
"Not confirmed" may already have arrived. Check the conversation before you
send it again.
`;

interface PackedItems {
  readonly files: readonly ZipEntry[];
  readonly items: readonly unknown[];
  readonly text: string;
  readonly missingFiles: number;
}

function itemHeading(item: RecoveryItem): string[] {
  const { createdAt, channelId, threadRootId, failureReason } = item;
  return [
    `--- ${STATE_LABELS[item.state]} ---`,
    ...(createdAt === null ? [] : [`Written: ${new Date(createdAt).toISOString()}`]),
    ...(channelId === null ? [] : [`Conversation: ${channelId}`]),
    ...(threadRootId === null ? [] : [`Thread: ${threadRootId}`]),
    ...(failureReason === null ? [] : [`Reason: ${failureReason}`]),
  ];
}

async function packItems({ account, readAttachment }: RecoveryArchiveInput): Promise<PackedItems> {
  const files: ZipEntry[] = [];
  const items: unknown[] = [];
  const lines: string[] = [];
  let missingFiles = 0;
  for (const item of account.items) {
    const attachments: unknown[] = [];
    lines.push(...itemHeading(item));
    for (const attachment of item.attachments) {
      // An unreadable local copy counts as missing; the text must still export.
      const bytes = (await readAttachment?.(attachment).catch(() => null)) ?? null;
      if (bytes === null) {
        missingFiles++;
        attachments.push({ ...attachment, status: "missing", path: null });
        lines.push(`Missing file: ${attachment.name} (not on this device)`);
        continue;
      }
      const path = attachmentPath(files.length + 1, attachment.name);
      files.push({ path, bytes });
      attachments.push({ ...attachment, status: "included", path });
      lines.push(`File: ${path}`);
    }
    lines.push("", item.text, "");
    items.push({ ...item, attachments });
  }
  return { files, items, text: lines.join("\n"), missingFiles };
}

/** Packs one account, or the unassigned legacy data, into a ZIP. Sends nothing. */
export async function createRecoveryArchive(input: RecoveryArchiveInput): Promise<RecoveryArchive> {
  const { account, workspace, client, now = new Date() } = input;
  const { files, items, text: messages, missingFiles } = await packItems(input);
  const count = (state: RecoveryState) =>
    account.items.filter((item) => item.state === state).length;
  const manifest = {
    format: "aulora-recovery",
    version: RECOVERY_VERSION,
    createdAt: now.getTime(),
    client,
    scope: account.userId === null ? "unassigned" : "account",
    server: account.server,
    workspace,
    userId: account.userId,
    counts: {
      drafts: count("draft"),
      uncertainSends: count("uncertain"),
      rejectedSends: count("rejected"),
      missingFiles,
    },
    items,
  };
  const documents: ZipEntry[] = [
    { path: "README.txt", bytes: utf8Encode(README) },
    { path: "manifest.json", bytes: utf8Encode(`${JSON.stringify(manifest, null, 2)}\n`) },
    { path: "messages.txt", bytes: utf8Encode(messages) },
  ];
  return {
    name: recoveryFileName(now),
    missingFiles,
    bytes: createZip([...documents, ...files], now),
  };
}
