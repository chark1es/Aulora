import { formatBytes } from "@aulora/core";

export { formatBytes } from "@aulora/core";

import type { TextTone } from "@aulora/ui-web";

/** Formats a storage quota; `0` means unlimited. */
export function formatQuota(bytes: number): string {
  return bytes <= 0 ? "Unlimited" : formatBytes(bytes);
}

/** Binary units the storage editor lets an operator pick from. */
export type ByteUnit = "KiB" | "MiB" | "GiB" | "TiB";

/** Binary (1024-based) byte factor for each selectable unit. */
export const BYTE_UNIT_BYTES: Record<ByteUnit, number> = {
  KiB: 1024,
  MiB: 1024 ** 2,
  GiB: 1024 ** 3,
  TiB: 1024 ** 4,
};

/** Dropdown options for {@link ByteUnit}, smallest first. */
export const BYTE_UNIT_OPTIONS: readonly { readonly value: ByteUnit; readonly label: string }[] = [
  { value: "KiB", label: "KiB" },
  { value: "MiB", label: "MiB" },
  { value: "GiB", label: "GiB" },
  { value: "TiB", label: "TiB" },
];

// Largest first, so the first exact match is the largest readable unit.
const BYTE_UNIT_DESCENDING: readonly ByteUnit[] = ["TiB", "GiB", "MiB", "KiB"];

/**
 * Splits a byte count into a number and a binary unit for the storage editor.
 * Picks the largest unit that divides the value exactly; when there is no exact
 * match it falls back to the largest unit with a whole-number magnitude.
 * `0` (unlimited) renders as `0 GiB`.
 */
export function splitByteSize(bytes: number): { value: string; unit: ByteUnit } {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return { value: "0", unit: "GiB" };
  }
  for (const unit of BYTE_UNIT_DESCENDING) {
    const factor = BYTE_UNIT_BYTES[unit];
    if (bytes % factor === 0) {
      return { value: String(bytes / factor), unit };
    }
  }
  for (const unit of BYTE_UNIT_DESCENDING) {
    const factor = BYTE_UNIT_BYTES[unit];
    if (bytes >= factor) {
      return { value: String(bytes / factor), unit };
    }
  }
  return { value: String(bytes / BYTE_UNIT_BYTES.KiB), unit: "KiB" };
}

/**
 * Composes a number string and a binary unit back into integer bytes, or `null`
 * when the value is not a finite, non-negative number. `"0"` is valid (unlimited)
 * and empty input is rejected so callers can treat it explicitly.
 */
export function composeByteSize(value: string, unit: ByteUnit): number | null {
  const trimmed = value.trim();
  if (trimmed === "") {
    return null;
  }
  const amount = Number(trimmed);
  if (!Number.isFinite(amount) || amount < 0) {
    return null;
  }
  return Math.round(amount * BYTE_UNIT_BYTES[unit]);
}

export type LicenseState = "unlicensed" | "active" | "expired" | "invalid";

export function licenseStateLabel(state: LicenseState): string {
  switch (state) {
    case "active":
      return "Active";
    case "expired":
      return "Expired";
    case "invalid":
      return "Invalid";
    default:
      return "Unlicensed";
  }
}

export function licenseStateTone(state: LicenseState): TextTone {
  switch (state) {
    case "active":
      return "secondary";
    case "expired":
    case "invalid":
      return "danger";
    default:
      return "accent";
  }
}

export type BackupStatus = "requested" | "running" | "succeeded" | "failed";

export function backupStatusLabel(status: BackupStatus): string {
  switch (status) {
    case "running":
      return "Running";
    case "succeeded":
      return "Succeeded";
    case "failed":
      return "Failed";
    default:
      return "Waiting";
  }
}

export function backupStatusTone(status: BackupStatus): TextTone {
  switch (status) {
    case "succeeded":
      return "secondary";
    case "failed":
      return "danger";
    case "running":
      return "accent";
    default:
      return "muted";
  }
}

export interface BackupProblem {
  readonly kind: "failed" | "missed";
  readonly since: number;
  readonly message?: string | null;
}

/** Says what is wrong with the backups and where an owner should look. */
export function backupProblemText(problem: BackupProblem): string {
  const since = formatTimestamp(problem.since);
  if (problem.kind === "missed") {
    return `No result from the backup runner since the night of ${since}. There may be no backup from then on. On the server, run "docker compose --profile backups up -d --no-deps backup", which also updates an old runner, and check "docker compose logs backup".`;
  }
  const reason = problem.message ?? "the runner gave no reason; see docker compose logs backup";
  return `The backup of ${since} failed: ${reason}`;
}

export interface NightlyOff {
  readonly since: number | null;
  readonly confirmed: boolean;
  readonly lastSuccessAt: number | null;
}

/**
 * Says since when nightly backups are off. Up to release 1.9.1 the runner made
 * them anyway, so an owner who never confirmed the setting may rely on them.
 */
export function nightlyOffText({ since, confirmed, lastSuccessAt }: NightlyOff): string {
  const last =
    lastSuccessAt === null
      ? "No successful backup is recorded."
      : `The last successful backup is from ${formatTimestamp(lastSuccessAt)}.`;
  if (confirmed && since !== null) {
    return `Nightly backups have been off since ${formatTimestamp(since)}. ${last}`;
  }
  const when = since === null ? "some time ago" : `after the night of ${formatTimestamp(since)}`;
  return `Nightly backups were turned off ${when}. Up to release 1.9.1 the backup runner ignored that. It now follows the setting, so no nightly backups are made. ${last} Turn them on if you rely on them.`;
}

/** The parts of `backups.status` a request depends on. Older servers send none. */
export interface BackupRunnerStatus {
  readonly runner?: { readonly seenAt: number | null; readonly skippedAt?: number | null };
  readonly request?: { readonly status: BackupStatus; readonly startedAt: number } | null;
  readonly frozen?: boolean;
}

export interface BackupRequestState {
  readonly allowed: boolean;
  readonly note: string | null;
}

/** The server applies the same limits; see `convex/lib/backupRequests.ts`. */
const RUNNER_SILENT_MS = 15 * 60_000;
const REQUEST_MAX_AGE_MS = 24 * 60 * 60_000;

/** Whether "Request backup now" would be answered, and what to say next to it. */
export function backupRequestState(
  status: BackupRunnerStatus | undefined,
  now: number,
): BackupRequestState {
  if (status === undefined) return { allowed: false, note: null };
  const { runner, request, frozen } = status;
  // A server from before runners took requests: leave the button as it was.
  if (runner === undefined) return { allowed: true, note: null };
  if (frozen === true) {
    return {
      allowed: false,
      note: "Backups can't be requested while this server is frozen for the move to Aulora 2.0.",
    };
  }
  if (runner.seenAt === null) {
    return {
      allowed: false,
      note: "No backup runner takes requests here. Start it, or update it together with the server: docker compose --profile backups up -d --no-deps backup",
    };
  }
  if (now - runner.seenAt > RUNNER_SILENT_MS) {
    return {
      allowed: false,
      note: `The backup runner has not reported since ${formatTimestamp(runner.seenAt)}, so it can't take a request. On the server, check: docker compose logs backup`,
    };
  }
  if (request && now - request.startedAt <= REQUEST_MAX_AGE_MS) {
    return {
      allowed: false,
      note:
        request.status === "running"
          ? "The requested backup is running."
          : "Waiting for the backup runner, which looks for requests twice a minute. A backup that is already running finishes first.",
    };
  }
  return { allowed: true, note: null };
}

/** Deterministic UTC timestamp for display and tests. */
export function formatTimestamp(ms: number): string {
  const iso = new Date(ms).toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}
