import { type ClientVersionPolicy, majorMove, NEXT_APPS_PAGE } from "@aulora/core";
import { Button, Heading, Text } from "@aulora/ui-native";
import { Linking, View } from "react-native";
import { MOBILE_CLIENT_VERSION, MOBILE_STORE_URL } from "../lib/client-version";
import { ScreenContainer } from "./layout/ScreenContainer";
import { RecoveryButton } from "./RecoveryButton";

/**
 * Blocks a native client older than the server’s minimum version. Mobile has no
 * in-app updater, so the action opens the platform’s store or beta channel. The
 * next major version has a page of its own: a store would replace this app on
 * every phone, also where the server hasn't moved.
 *
 * A server that moves to the next major version asks for its app before it has
 * moved. Until then there is nothing to update to, and the operator may go back.
 *
 * A phone that is too old for that app keeps this one. `needs` names the system
 * that it asks for, and `address` is the workspace’s, for a browser.
 */
export function ClientVersionRequired({
  policy,
  serverVersion,
  address,
  needs,
  onSwitchServer,
}: {
  readonly policy: ClientVersionPolicy;
  readonly serverVersion: string | undefined;
  readonly address: string;
  readonly needs: string | null;
  readonly onSwitchServer: () => void;
}) {
  const minimum = policy.minClientVersion ?? "a newer release";
  const move = majorMove(MOBILE_CLIENT_VERSION, policy, serverVersion);
  const switchServer = (
    <Button variant="ghost" onPress={onSwitchServer}>
      Use a different server
    </Button>
  );
  if (move === "waiting") {
    return (
      <ScreenContainer scrollable className="flex-1 bg-bg min-w-0">
        <View className="grow items-center justify-center gap-4 px-8 min-w-0">
          <Heading level={2}>This server is moving</Heading>
          <Text tone="muted" size="base" className="text-center">
            It moves to Aulora v{minimum} and can’t be used until that is done. You can get the new
            version here afterwards.
          </Text>
          {switchServer}
          <RecoveryButton />
        </View>
      </ScreenContainer>
    );
  }
  if (move === "ready" && needs !== null) {
    return (
      <ScreenContainer scrollable className="flex-1 bg-bg min-w-0">
        <View className="grow items-center justify-center gap-4 px-8 min-w-0">
          <Heading level={2}>This phone is too old for Aulora 2</Heading>
          <Text tone="muted" size="base" className="text-center">
            This workspace has moved to Aulora 2. The app for it needs {needs} or newer, so this one
            stays as it is. Open the workspace in an up-to-date browser instead.
          </Text>
          <Text tone="muted" size="sm" className="text-center">
            Workspaces that haven’t moved still open here. Drafts and unsent messages stay on this
            device. You can export them.
          </Text>
          <Button onPress={() => void Linking.openURL(address)}>Open in browser</Button>
          {switchServer}
          <RecoveryButton />
        </View>
      </ScreenContainer>
    );
  }
  return (
    <ScreenContainer scrollable className="flex-1 bg-bg min-w-0">
      <View className="grow items-center justify-center gap-4 px-8 min-w-0">
        <Heading level={2}>Update required</Heading>
        <Text tone="muted" size="base" className="text-center">
          This workspace needs Aulora v{minimum} or newer. You are running{" "}
          {MOBILE_CLIENT_VERSION === "0.0.0-dev"
            ? "a development build"
            : `v${MOBILE_CLIENT_VERSION}`}
          .
        </Text>
        <Text tone="muted" size="sm" className="text-center">
          Install the newer build before signing in so your messages and calls stay compatible with
          the server. Drafts and unsent messages on this device don’t move to the new version, so
          export them first.
        </Text>
        {move === "ready" && (
          <Text tone="muted" size="sm" className="text-center">
            Aulora 2 works only with servers that have moved. Open your other workspaces in a
            browser until they have.
          </Text>
        )}
        {move === "ready" ? (
          <Button onPress={() => void Linking.openURL(NEXT_APPS_PAGE)}>Get Aulora 2</Button>
        ) : (
          <Button onPress={() => void Linking.openURL(MOBILE_STORE_URL)}>Open store</Button>
        )}
        {switchServer}
        <RecoveryButton />
      </View>
    </ScreenContainer>
  );
}
