import { bridgePhase } from "@aulora/core";
import { Button, Text } from "@aulora/ui-native";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { useQuery } from "convex/react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { Linking, View } from "react-native";
import { api } from "../../../../packages/convex/convex/_generated/api";
import { MOBILE_STORE_URL, mobileVersionState } from "../lib/client-version";
import { RecoveryButton } from "./RecoveryButton";

const DISMISSED_KEY = "aulora:client-version-dismissed";

/** The recommended version the person put off; undefined until storage answers. */
function useDismissedVersion() {
  const [dismissed, setDismissed] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    void AsyncStorage.getItem(DISMISSED_KEY)
      .catch(() => null)
      .then(setDismissed);
  }, []);
  const dismiss = (version: string) => {
    setDismissed(version);
    void AsyncStorage.setItem(DISMISSED_KEY, version).catch(() => undefined);
  };
  return { dismissed, dismiss };
}

/**
 * The bar above the chat: a recommended update, or the server's move to 2.0.
 * Undefined until one is needed. Afterwards it stays defined, because adding or
 * removing the bar rebuilds the panes below it.
 */
export function useWorkspaceNotice(): ReactNode | undefined {
  const config = useQuery(api.server.publicConfig, {});
  const { dismissed, dismiss } = useDismissedVersion();
  const shown = useRef(false);
  const phase = bridgePhase(config);
  const policy = config?.clientVersion ?? null;
  const version = policy?.recommendedClientVersion ?? null;
  const recommended =
    version !== null &&
    dismissed !== undefined &&
    dismissed !== version &&
    mobileVersionState(policy) === "recommended";
  if (phase !== "open" || recommended) shown.current = true;
  if (!shown.current) return undefined;
  return (
    <>
      {phase !== "open" && <ServerMoveNotice frozen={phase === "frozen"} />}
      {recommended && (
        <ClientVersionNotice
          version={version}
          onDismiss={() => {
            dismiss(version);
          }}
        />
      )}
    </>
  );
}

function ServerMoveNotice({ frozen }: { readonly frozen: boolean }) {
  return (
    <View className="gap-1 border-b border-border bg-surface-2 px-4 py-2">
      <Text size="sm" accessibilityRole="alert">
        {frozen
          ? "This server is moving to Aulora 2.0. You can read, but new messages stay on this device."
          : "This server is about to move to Aulora 2.0. Calls are paused. Please finish sending now."}
      </Text>
      {frozen && <RecoveryButton />}
    </View>
  );
}

function ClientVersionNotice({
  version,
  onDismiss,
}: {
  readonly version: string;
  readonly onDismiss: () => void;
}) {
  return (
    <View className="flex-row items-center gap-2 border-b border-border bg-surface-2 px-4 py-2">
      <Text size="sm" className="min-w-0 flex-1">
        Aulora v{version} is available.
      </Text>
      <Button size="sm" variant="ghost" onPress={onDismiss}>
        Later
      </Button>
      <Button size="sm" onPress={() => void Linking.openURL(MOBILE_STORE_URL)}>
        Update
      </Button>
    </View>
  );
}
