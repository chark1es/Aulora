import { type ServerProfile, userFacingError, webLocalStorageStore } from "@aulora/core";
import { createRecoveryArchive } from "@aulora/core/recovery";
import { Button, ConfirmDialog, Modal, Spinner, Text } from "@aulora/ui-web";
import { useCallback, useEffect, useState } from "react";
import { CLIENT_VERSION } from "../lib/client-version";
import { isDesktop } from "../lib/desktop";
import {
  asRecoveryAccount,
  collectRecovery,
  type LocalRecovery,
  type LocalRecoveryAccount,
} from "../lib/recovery";
import { saveRecoveryArchive } from "../lib/recovery-file";
import { serverOrigin } from "../lib/storage-scope";

function workspaceName(
  account: LocalRecoveryAccount,
  profiles: readonly ServerProfile[],
): string | null {
  const { server } = account;
  if (server === null) return null;
  const profile = profiles.find((entry) =>
    [entry.convexUrl, entry.siteUrl, entry.baseUrl].some((url) => serverOrigin(url) === server),
  );
  return profile?.name ?? null;
}

function count(value: number, noun: string): string {
  return `${value} ${noun}${value === 1 ? "" : "s"}`;
}

function summary(account: LocalRecoveryAccount): string {
  const drafts = account.entries.filter((entry) => entry.item.state === "draft").length;
  const sends = account.entries.length - drafts;
  return [
    ...(sends > 0 ? [count(sends, "unsent message")] : []),
    ...(drafts > 0 ? [count(drafts, "draft")] : []),
  ].join(" and ");
}

/** The export itself. It only reads this device, and it never sends anything. */
export default function RecoveryDialog({ onClose }: { readonly onClose: () => void }) {
  const [found, setFound] = useState<LocalRecovery | null>(null);
  const [profiles, setProfiles] = useState<readonly ServerProfile[]>([]);

  const reload = useCallback(async () => {
    setFound(await collectRecovery());
  }, []);
  useEffect(() => {
    void reload();
    void webLocalStorageStore()
      .list()
      .then(setProfiles)
      .catch(() => undefined);
  }, [reload]);

  return (
    <Modal open onClose={onClose} label="Export unsent messages" size="md">
      <div className="flex flex-col gap-4">
        <Text tone="muted" size="sm">
          Save the drafts and unsent messages kept on this device. The file is private: anyone who
          opens it can read them. Nothing is sent.
        </Text>
        {found === null && <Spinner size={20} label="Looking for unsent messages" />}
        {found?.accounts.length === 0 && (
          <Text size="sm">
            {found.incomplete
              ? "Couldn’t read every message store on this device."
              : "There are no unsent messages or drafts on this device."}
          </Text>
        )}
        {found !== null && found.accounts.length > 0 && found.incomplete && (
          <Text tone="danger" size="sm" role="alert">
            Some stores couldn’t be read, so this list may be incomplete.
          </Text>
        )}
        {found?.accounts.map((account) => (
          <AccountExport
            key={`${account.server ?? ""}:${account.userId ?? ""}`}
            account={account}
            workspace={workspaceName(account, profiles)}
            onRemoved={reload}
          />
        ))}
      </div>
    </Modal>
  );
}

/** Saving one account, and removing its originals once the person confirms. */
function useAccountExport(
  account: LocalRecoveryAccount,
  workspace: string | null,
  onRemoved: () => Promise<void>,
) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [missingFiles, setMissingFiles] = useState<number | null>(null);
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (cause) {
      setError(userFacingError(cause));
    } finally {
      setBusy(false);
    }
  };
  const save = () =>
    run(async () => {
      const archive = await createRecoveryArchive({
        account: asRecoveryAccount(account),
        workspace,
        client: { platform: isDesktop() ? "desktop" : "web", version: CLIENT_VERSION },
      });
      if (await saveRecoveryArchive(archive)) setMissingFiles(archive.missingFiles);
    });
  const remove = () =>
    run(async () => {
      for (const entry of account.entries) await entry.discard();
      await onRemoved();
    });
  return { busy, error, missingFiles, save, remove };
}

function AccountExport({
  account,
  workspace,
  onRemoved,
}: {
  readonly account: LocalRecoveryAccount;
  readonly workspace: string | null;
  readonly onRemoved: () => Promise<void>;
}) {
  const { busy, error, missingFiles, save, remove } = useAccountExport(
    account,
    workspace,
    onRemoved,
  );
  const title = account.userId === null ? "From an older version" : (workspace ?? account.server);
  const owner = account.userId === null ? "The account is unknown." : `Account ${account.userId}`;
  return (
    <section
      aria-label={title ?? undefined}
      className="flex flex-col gap-2 rounded-card bg-surface-3 p-3"
    >
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <Text size="sm" className="truncate font-medium">
            {title}
          </Text>
          <Text tone="muted" size="xs">
            {summary(account)}. {owner}
          </Text>
        </div>
        <Button size="sm" loading={busy} onClick={() => void save()}>
          Save file
        </Button>
      </div>
      {account.entries.some((entry) => entry.item.state === "uncertain") && (
        <Text tone="muted" size="xs">
          Some messages were never confirmed and may already have arrived. Check the conversation
          before you send them again.
        </Text>
      )}
      {missingFiles !== null && <Saved missingFiles={missingFiles} onRemove={remove} />}
      {error !== null && (
        <Text tone="danger" size="xs" role="alert">
          {error}
        </Text>
      )}
    </section>
  );
}

function Saved({
  missingFiles,
  onRemove,
}: {
  readonly missingFiles: number;
  readonly onRemove: () => Promise<void>;
}) {
  const [confirming, setConfirming] = useState(false);
  const missing = count(missingFiles, "attachment");
  return (
    <div className="flex flex-col items-start gap-2" role="status">
      <Text size="xs">
        {missingFiles > 0 && `The file names ${missing} that this device doesn’t have. `}
        Saved. Open the file to check it. Your originals are still here.
      </Text>
      <Button
        size="sm"
        variant="ghost"
        onClick={() => {
          setConfirming(true);
        }}
      >
        Remove from this device
      </Button>
      <ConfirmDialog
        open={confirming}
        onClose={() => {
          setConfirming(false);
        }}
        title="Remove the originals?"
        description="Do this only after you have opened the saved file. The messages can’t be recovered from this device afterwards."
        confirmLabel="Remove originals"
        variant="danger"
        onConfirm={() => {
          setConfirming(false);
          void onRemove();
        }}
      />
    </div>
  );
}
