import { userFacingError } from "@aulora/core";
import { createRecoveryArchive } from "@aulora/core/recovery";
import { Button, Spinner, Text } from "@aulora/ui-native";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { useCallback, useEffect, useState } from "react";
import { Alert, Platform, View } from "react-native";
import { MOBILE_CLIENT_VERSION } from "../lib/client-version";
import { readLocalAttachment, saveRecoveryArchive } from "../lib/migration-files";
import { collectRecovery, type LocalRecoveryAccount } from "../lib/recovery";
import { useProfiles } from "../providers/ProfileProvider";
import { BottomSheet } from "./chat/BottomSheet";

function count(value: number, noun: string): string {
  return `${value} ${noun}${value === 1 ? "" : "s"}`;
}

function summary(account: LocalRecoveryAccount): string {
  const drafts = account.items.filter((item) => item.state === "draft").length;
  const sends = account.items.length - drafts;
  return [
    ...(sends > 0 ? [count(sends, "unsent message")] : []),
    ...(drafts > 0 ? [count(drafts, "draft")] : []),
  ].join(" and ");
}

/** The export itself. It only reads this device, and it never sends anything. */
export function RecoverySheet({
  visible,
  onClose,
}: {
  readonly visible: boolean;
  readonly onClose: () => void;
}) {
  const [accounts, setAccounts] = useState<readonly LocalRecoveryAccount[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(async () => {
    setError(null);
    try {
      setAccounts(await collectRecovery(AsyncStorage));
    } catch (cause) {
      setAccounts([]);
      setError(userFacingError(cause));
    }
  }, []);
  useEffect(() => {
    if (visible) void reload();
  }, [visible, reload]);

  return (
    <BottomSheet visible={visible} title="Export unsent messages" onClose={onClose}>
      <View className="gap-4 px-4 pb-2">
        <Text size="sm" tone="muted">
          Save the drafts and unsent messages kept on this device. The file is private: anyone who
          opens it can read them. Nothing is sent.
        </Text>
        {accounts === null && <Spinner size={20} label="Looking for unsent messages" />}
        {error !== null && (
          <Text size="sm" tone="danger" accessibilityRole="alert">
            Couldn’t read the messages on this device. {error}
          </Text>
        )}
        {accounts?.length === 0 && error === null && (
          <Text size="sm">There are no unsent messages or drafts on this device.</Text>
        )}
        {accounts?.map((account) => (
          <AccountExport
            key={`${account.server ?? ""}:${account.userId ?? ""}`}
            account={account}
            onRemoved={reload}
          />
        ))}
      </View>
    </BottomSheet>
  );
}

function AccountExport({
  account,
  onRemoved,
}: {
  readonly account: LocalRecoveryAccount;
  readonly onRemoved: () => Promise<void>;
}) {
  const { profiles } = useProfiles();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [missingFiles, setMissingFiles] = useState<number | null>(null);
  const workspace =
    profiles.find((profile) =>
      [profile.convexUrl, profile.siteUrl, profile.baseUrl].includes(account.server ?? ""),
    )?.name ?? null;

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
      const { server, userId, items } = account;
      const archive = await createRecoveryArchive({
        account: { server, userId, items },
        workspace,
        client: { platform: Platform.OS, version: MOBILE_CLIENT_VERSION },
        readAttachment: readLocalAttachment,
      });
      if (await saveRecoveryArchive(archive)) setMissingFiles(archive.missingFiles);
    });
  const confirmRemove = () => {
    Alert.alert(
      "Remove the originals?",
      "Do this only after you have opened the saved file. The messages can’t be recovered from this device afterwards.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Remove originals",
          style: "destructive",
          onPress: () => {
            void run(async () => {
              await account.discard();
              await onRemoved();
            });
          },
        },
      ],
    );
  };

  return (
    <View className="gap-2 rounded-card bg-surface-2 p-3">
      <Text size="sm" className="font-medium">
        {workspace ?? account.server}
      </Text>
      <Text size="xs" tone="muted">
        {summary(account)}. Account {account.userId}
      </Text>
      {account.items.some((item) => item.state === "uncertain") && (
        <Text size="xs" tone="muted">
          Some messages were never confirmed and may already have arrived. Check the conversation
          before you send them again.
        </Text>
      )}
      <Button size="sm" loading={busy} onPress={() => void save()}>
        Save file
      </Button>
      {missingFiles !== null && (
        <>
          <Text size="xs">
            {missingFiles > 0
              ? `Saved without ${count(missingFiles, "attachment")} not kept on this device. The file names them.`
              : "Saved."}{" "}
            Open the file to check it. Your originals are still here.
          </Text>
          <Button size="sm" variant="ghost" onPress={confirmRemove}>
            Remove from this device
          </Button>
        </>
      )}
      {error !== null && (
        <Text size="xs" tone="danger" accessibilityRole="alert">
          {error}
        </Text>
      )}
    </View>
  );
}
