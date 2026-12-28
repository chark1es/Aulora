/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import type { ServerProfile } from "@aulora/core";
import { majorMove, setProviderTokenIdentity, subscribeAuthChanged } from "@aulora/core";
import { Spinner, Text } from "@aulora/ui-native";
import type { ConvexReactClient } from "convex/react";
import { useQuery } from "convex/react";
import { useRouter } from "expo-router";
import { useEffect, useState } from "react";
import { api } from "../../../../packages/convex/convex/_generated/api";
import type { AuloraAuthClient } from "../lib/auth-client";
import { MOBILE_CLIENT_VERSION, mobileVersionState } from "../lib/client-version";
import type { CookieStore } from "../lib/cookie-fetch";
import { bindPendingInvite } from "../lib/pending-invite";
import { deleteAccountAction, signOutAction } from "../lib/session-account-actions";
import { useStuckTimeout } from "../lib/stuck-timeout";
import { useAccountScope } from "../lib/use-account-scope";
import { useMovedServer } from "../lib/use-moved-server";
import { useNextAppNeeds } from "../lib/use-next-app-needs";
import { ChatProvider } from "../providers/ChatProvider";
import { useProfiles } from "../providers/ProfileProvider";
import { SoundProvider } from "../providers/SoundProvider";
import { VoiceProvider } from "../providers/VoiceProvider";
import { ClientVersionRequired } from "./ClientVersionGate";
import {
  ConnectionRecoveryActions,
  type ConnectionRecoveryActionsProps,
} from "./ConnectionRecoveryActions";
import { ChatScreen } from "./chat/ChatScreen";
import { WorkspaceSwitcherSheet } from "./chat/WorkspaceSwitcherSheet";
import { ScreenContainer } from "./layout/ScreenContainer";
import { MembershipGate } from "./MembershipGate";
import { QueryErrorBoundary } from "./QueryErrorBoundary";
import { SetupScreen } from "./SetupScreen";
import { SignInScreen } from "./SignInScreen";

export interface SessionGateProps {
  readonly profile: ServerProfile;
  readonly authClient: AuloraAuthClient;
  readonly cookieStore: CookieStore;
  readonly client: ConvexReactClient;
}

/** Chooses between the sign-in screen and the signed-in chat surface. */
export function SessionGate({ profile, authClient, cookieStore, client }: SessionGateProps) {
  const session = authClient.useSession();
  const config = useQuery(api.server.publicConfig, {});
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [sessionAttempt, setSessionAttempt] = useState(0);
  const router = useRouter();
  const { profiles, remove } = useProfiles();
  const sessionStuck = useStuckTimeout(session.isPending, sessionAttempt);
  const canRemoveServer = profiles.some((entry) => entry.id === profile.id);

  const backToConnect = () => {
    router.push("/connect");
  };

  const identity = session.data?.user?.id ?? null;
  useEffect(() => {
    bindPendingInvite(identity);
  }, [identity]);

  // Bind the Convex token cache to this Better Auth session. Sign-out resets it
  // synchronously below; this covers an account switch inside one client, where
  // the next transient failure would otherwise serve the previous person’s
  // token. The session id is not part of the native session payload, so the
  // user id is the identity here.
  useEffect(() => {
    if (identity !== null) {
      setProviderTokenIdentity(authClient, identity);
    }
  }, [authClient, identity]);

  // A native OAuth finish in the system browser persists a token outside this
  // client’s session atom; re-check once that route says the session changed.
  useEffect(
    () =>
      subscribeAuthChanged(() => {
        void session.refetch();
      }),
    [session],
  );

  // A server that has moved can be out of reach at its old API address.
  const moved = useMovedServer(
    profile.baseUrl,
    config === undefined ||
      majorMove(MOBILE_CLIENT_VERSION, config.clientVersion, config.version) === "waiting",
  );
  const versionPolicy = moved?.policy ?? config?.clientVersion ?? null;
  const serverVersion = moved?.version ?? config?.version;
  const nextAppNeeds = useNextAppNeeds(
    majorMove(MOBILE_CLIENT_VERSION, versionPolicy, serverVersion) === "ready",
  );

  // Compatibility gate: all hooks above run unconditionally, so returning here
  // is safe even when the config query resolves later.
  if (versionPolicy !== null && mobileVersionState(versionPolicy) === "required") {
    return (
      <ClientVersionRequired
        policy={versionPolicy}
        serverVersion={serverVersion}
        address={profile.baseUrl}
        needs={nextAppNeeds}
        onSwitchServer={backToConnect}
      />
    );
  }

  // A fresh instance has no owner to sign in with; claim it first. An older
  // backend omits the field, so this stays false during a mixed rollout.
  if (config?.setupRequired === true) {
    return (
      <ScreenContainer scrollable className="flex-1 min-w-0">
        <SetupScreen
          profile={profile}
          authClient={authClient}
          onConnectDifferentServer={backToConnect}
        />
      </ScreenContainer>
    );
  }

  if (session.isPending) {
    return (
      <SessionPending
        stuck={sessionStuck}
        recovery={{
          serverName: profile.name,
          canRemoveServer,
          onRetry: () => {
            void session.refetch();
            setSessionAttempt((attempt) => attempt + 1);
          },
          onSwitchServer: backToConnect,
          onRemoveServer: () => {
            // The screen leaves either way; a refused write just keeps the
            // saved profile for the next launch.
            void remove(profile.id).catch(() => undefined);
            backToConnect();
          },
        }}
      />
    );
  }

  const user = session.data?.user;
  if (user !== undefined && user !== null) {
    return (
      <SignedInChat
        profile={profile}
        authClient={authClient}
        client={client}
        user={user}
        onSwitchServer={backToConnect}
      />
    );
  }

  // The chat surface lays out its own safe areas; only sign-in needs the frame.
  return (
    <ScreenContainer scrollable className="flex-1 min-w-0">
      <SignInScreen
        profile={profile}
        authClient={authClient}
        cookieStore={cookieStore}
        onOpenWorkspaces={() => {
          setSwitcherOpen(true);
        }}
        onConnectDifferentServer={backToConnect}
      />
      <WorkspaceSwitcherSheet
        visible={switcherOpen}
        onClose={() => {
          setSwitcherOpen(false);
        }}
      />
    </ScreenContainer>
  );
}

function SessionPending({
  stuck,
  recovery,
}: {
  readonly stuck: boolean;
  readonly recovery: ConnectionRecoveryActionsProps;
}) {
  return (
    <ScreenContainer
      scrollable
      className="flex-1 px-6 min-w-0"
      contentContainerStyle={{ alignItems: "center" }}
    >
      <Spinner size={28} label="Checking your session" />
      <Text size="sm" tone="muted" className="text-center">
        Checking your session…
      </Text>
      {stuck && (
        <>
          <Text size="sm" tone="muted" className="text-center">
            This is taking longer than usual.
          </Text>
          <ConnectionRecoveryActions {...recovery} />
        </>
      )}
    </ScreenContainer>
  );
}

function SignedInChat({
  profile,
  authClient,
  client,
  user,
  onSwitchServer,
}: {
  readonly profile: ServerProfile;
  readonly authClient: AuloraAuthClient;
  readonly client: ConvexReactClient;
  readonly onSwitchServer: () => void;
  readonly user: {
    readonly id: string;
    readonly name?: string | null;
    readonly email?: string | null;
  };
}) {
  const accountScope = useAccountScope(user.id);
  const signOut = signOutAction(authClient, accountScope);
  const deleteAccount = deleteAccountAction(authClient, accountScope);
  return (
    <QueryErrorBoundary
      client={client}
      onSignOut={() => void signOut()}
      onSwitchServer={onSwitchServer}
    >
      <MembershipGate
        workspaceIconSeed={profile.iconSeed}
        signedInAs={user.email ?? user.name ?? null}
        onSignOut={() => void signOut()}
        onDeleteAccount={deleteAccount}
      >
        <SoundProvider>
          <ChatProvider key={user.id} client={client} userId={user.id}>
            <VoiceProvider client={client} userId={user.id}>
              <ChatScreen
                workspaceName={profile.name}
                ownUserId={user.id}
                ownDisplayName={user.name ?? user.email ?? "You"}
                onSignOut={signOut}
                onDeleteAccount={deleteAccount}
              />
            </VoiceProvider>
          </ChatProvider>
        </SoundProvider>
      </MembershipGate>
    </QueryErrorBoundary>
  );
}
