import { userFacingError } from "@aulora/core";
import { Button, Text } from "@aulora/ui-web";
import { useMutation, useQuery } from "convex/react";
import type { FunctionReturnType } from "convex/server";
import { useEffect, useState } from "react";
import { api } from "../../../../../../packages/convex/convex/_generated/api";
import {
  backupProblemText,
  backupRequestState,
  backupStatusLabel,
  backupStatusTone,
  formatBytes,
  formatQuota,
  formatTimestamp,
  nightlyOffText,
} from "../../../lib/instance-admin";
import { SettingsGroup, SettingsGroupRow } from "../SettingsGroup";
import { SettingsSection } from "../SettingsSection";
import { UpdatesCard } from "./UpdatesCard";

export type Overview = FunctionReturnType<typeof api.instance.overview>;

/** `null` when all is well, and on an older server, which doesn't send the field. */
function backupProblemOf(backups: Overview["backups"]): string | null {
  const problem = backups.problem ?? null;
  return problem === null ? null : backupProblemText(problem);
}

function lastRunText({ lastRun }: Overview["backups"]): string {
  if (lastRun === null) return "No runs recorded yet.";
  return `Last run ${backupStatusLabel(lastRun.status)} at ${formatTimestamp(lastRun.startedAt)}.`;
}

/** At-a-glance server status: version, counts, storage, license and backups. */
export function OverviewSection({ overview }: { readonly overview: Overview }) {
  const backupProblem = backupProblemOf(overview.backups);
  const off = overview.backups.off ?? null;
  const offText = off === null ? null : nightlyOffText(off);
  return (
    <div className="flex flex-col gap-6" data-testid="instance-overview">
      <UpdatesCard />
      <SettingsGroup>
        <SettingsGroupRow label="Server" description={`Aulora v${overview.version}`}>
          <span className="text-[13px] text-text">API v{overview.apiVersion}</span>
        </SettingsGroupRow>
        <SettingsGroupRow label="Members" description="People and bots in this workspace.">
          <span className="text-[13px] tabular-nums text-text">{overview.counts.members}</span>
        </SettingsGroupRow>
        <SettingsGroupRow label="Channels">
          <span className="text-[13px] tabular-nums text-text">{overview.counts.channels}</span>
        </SettingsGroupRow>
        <SettingsGroupRow label="Devices">
          <span className="text-[13px] tabular-nums text-text">{overview.counts.devices}</span>
        </SettingsGroupRow>
        <SettingsGroupRow label="Files">
          <span className="text-[13px] tabular-nums text-text">{overview.counts.files}</span>
        </SettingsGroupRow>
        <SettingsGroupRow
          label="Storage used"
          description={`Quota ${formatQuota(overview.storage.quotaBytes)} · max upload ${formatBytes(overview.storage.maxUploadBytes)}`}
        >
          <span className="text-[13px] tabular-nums text-text">
            {formatBytes(overview.storage.usedBytes)}
          </span>
        </SettingsGroupRow>
        <SettingsGroupRow label="License" description={overview.license.note}>
          <span className="text-[13px] capitalize text-text">{overview.license.state}</span>
        </SettingsGroupRow>
        <SettingsGroupRow
          label="Backups"
          description={backupProblem ?? offText ?? lastRunText(overview.backups)}
        >
          {backupProblem === null && off?.confirmed !== false ? (
            <span className="text-[13px] text-text">
              {overview.backups.enabled ? "Enabled" : "Disabled"}
            </span>
          ) : (
            <Text tone="danger" size="sm">
              Needs attention
            </Text>
          )}
        </SettingsGroupRow>
      </SettingsGroup>
    </div>
  );
}

/** The time, refreshed often enough to notice a runner that went silent. */
function useMinuteClock(): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Date.now());
    }, 60_000);
    return () => {
      clearInterval(timer);
    };
  }, []);
  return now;
}

export function BackupsSection({ overview }: { readonly overview: Overview }) {
  const backups = useQuery(api.backups.list, {});
  const status = useQuery(api.backups.status, {});
  const request = backupRequestState(status, useMinuteClock());
  const updateBackups = useMutation(api.instance.updateBackups);
  const requestBackup = useMutation(api.backups.request);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const problem = backupProblemOf(overview.backups);
  // Older servers don't send `off`.
  const off = overview.backups.off ?? null;
  const skippedAt = status?.runner?.skippedAt ?? null;

  async function run(task: () => Promise<unknown>): Promise<void> {
    setError(null);
    setBusy(true);
    try {
      await task();
    } catch (cause) {
      setError(userFacingError(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-8" data-testid="instance-backups">
      <SettingsSection
        title="Backups"
        description="The Convex cron records a nightly intent at 03:00 UTC. The backup runner exports Convex and dumps Postgres to S3, then reports back here."
      >
        <Text size="sm" tone={overview.backups.runnerConfigured ? "secondary" : "danger"}>
          {overview.backups.runnerConfigured
            ? "Backup runner token is configured."
            : "No BACKUP_TOKEN set: the runner cannot record results yet."}
        </Text>
        {problem !== null && (
          <Text size="sm" tone="danger" role="alert" data-testid="instance-backup-problem">
            {problem}
          </Text>
        )}
        {off !== null && (
          <Text
            size="sm"
            tone={off.confirmed ? "secondary" : "danger"}
            data-testid="instance-backup-off"
          >
            {nightlyOffText(off)}
            {skippedAt !== null && ` The runner last skipped one at ${formatTimestamp(skippedAt)}.`}
          </Text>
        )}
        <div className="flex flex-wrap items-center gap-2">
          {off?.confirmed === false && (
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => {
                void run(() => updateBackups({ enabled: false }));
              }}
            >
              Keep them off
            </Button>
          )}
          <Button
            variant="secondary"
            disabled={busy}
            onClick={() => {
              void run(() => updateBackups({ enabled: !overview.backups.enabled }));
            }}
          >
            {overview.backups.enabled ? "Disable nightly backups" : "Enable nightly backups"}
          </Button>
          <Button
            disabled={busy || !request.allowed}
            onClick={() => {
              void run(() => requestBackup({}));
            }}
          >
            Request backup now
          </Button>
        </div>
        {request.note !== null && (
          <Text size="sm" tone="secondary" role="status" data-testid="instance-backup-request">
            {request.note}
          </Text>
        )}
        {error !== null && (
          <Text tone="danger" size="sm" role="alert">
            {error}
          </Text>
        )}
        <ul
          className="divide-y divide-border/60 border-y border-border/60"
          data-testid="instance-backup-list"
        >
          {(backups ?? []).map((entry) => (
            <li key={entry.id} className="flex min-h-[44px] items-center px-4 py-2.5">
              <div className="flex flex-col">
                <Text size="sm" tone={backupStatusTone(entry.status)} mono>
                  {backupStatusLabel(entry.status)} · {entry.trigger}
                </Text>
                <Text size="xs" tone="muted">
                  {formatTimestamp(entry.startedAt)}
                  {entry.sizeBytes !== null ? ` · ${formatBytes(entry.sizeBytes)}` : ""}
                  {entry.location !== null ? ` · ${entry.location}` : ""}
                </Text>
                {entry.status === "failed" && entry.message !== null && (
                  <Text size="xs" tone="danger">
                    {entry.message}
                  </Text>
                )}
              </div>
            </li>
          ))}
          {backups !== undefined && backups.length === 0 && (
            <li className="px-4 py-5 text-center">
              <Text tone="muted" size="sm">
                No backup runs yet.
              </Text>
            </li>
          )}
        </ul>
      </SettingsSection>
    </div>
  );
}
