import type { ReactElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

/** The 2.0 cutover sets the minimum to 2.0.0. No session state may bypass it. */

const state = vi.hoisted(() => ({ config: undefined as unknown }));
const system = vi.hoisted(() => ({ version: "18.0" }));
const ADDRESS = "https://chat.example.com";

vi.mock("react", async (original) => ({
  ...(await original<typeof import("react")>()),
  useState: (initial: unknown) => [initial, vi.fn()],
  useEffect: vi.fn(),
}));
vi.mock("react-native", () => ({
  Platform: {
    OS: "ios",
    get Version() {
      return system.version;
    },
  },
}));
vi.mock("expo-application", () => ({ nativeApplicationVersion: "1.9.1" }));
vi.mock("expo-router", () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock("convex/react", () => ({ useQuery: () => state.config }));
vi.mock("@aulora/ui-native", () => ({ Spinner: "Spinner", Text: "Text" }));
vi.mock("../src/lib/pending-invite", () => ({ bindPendingInvite: vi.fn() }));
vi.mock("../src/lib/session-account-actions", () => ({
  deleteAccountAction: vi.fn(),
  signOutAction: vi.fn(),
}));
vi.mock("../src/lib/stuck-timeout", () => ({ useStuckTimeout: () => false }));
vi.mock("../src/lib/use-account-scope", () => ({ useAccountScope: vi.fn() }));
vi.mock("../src/providers/ChatProvider", () => ({ ChatProvider: "ChatProvider" }));
vi.mock("../src/providers/ProfileProvider", () => ({
  useProfiles: () => ({ profiles: [], remove: vi.fn() }),
}));
vi.mock("../src/providers/SoundProvider", () => ({ SoundProvider: "SoundProvider" }));
vi.mock("../src/providers/VoiceProvider", () => ({ VoiceProvider: "VoiceProvider" }));
vi.mock("../src/components/ClientVersionGate", () => ({
  ClientVersionRequired: "ClientVersionRequired",
}));
vi.mock("../src/components/ConnectionRecoveryActions", () => ({
  ConnectionRecoveryActions: "ConnectionRecoveryActions",
}));
vi.mock("../src/components/chat/ChatScreen", () => ({ ChatScreen: "ChatScreen" }));
vi.mock("../src/components/chat/WorkspaceSwitcherSheet", () => ({
  WorkspaceSwitcherSheet: "WorkspaceSwitcherSheet",
}));
vi.mock("../src/components/layout/ScreenContainer", () => ({ ScreenContainer: "ScreenContainer" }));
vi.mock("../src/components/MembershipGate", () => ({ MembershipGate: "MembershipGate" }));
vi.mock("../src/components/QueryErrorBoundary", () => ({
  QueryErrorBoundary: "QueryErrorBoundary",
}));
vi.mock("../src/components/SetupScreen", () => ({ SetupScreen: "SetupScreen" }));
vi.mock("../src/components/SignInScreen", () => ({ SignInScreen: "SignInScreen" }));

import { SessionGate } from "../src/components/SessionGate";

const SESSIONS = {
  "signed in": { data: { user: { id: "u1" } }, isPending: false },
  "signed out or expired": { data: null, isPending: false },
  "still loading": { data: null, isPending: true },
};

function gate(session: object) {
  const authClient = { useSession: () => ({ ...session, refetch: vi.fn() }) };
  return SessionGate({
    profile: { id: "p1", name: "Acme", baseUrl: ADDRESS },
    authClient,
    cookieStore: {},
    client: {},
  } as never) as ReactElement;
}

function config(clientVersion: object) {
  return { setupRequired: false, version: "1.9.2", clientVersion };
}

beforeEach(() => {
  state.config = undefined;
});

describe("mobile session gate", () => {
  it.each(Object.entries(SESSIONS))("shows the update screen when %s", (_name, session) => {
    state.config = config({ minClientVersion: "2.0.0", recommendedClientVersion: null });
    const screen = gate(session);
    expect(screen.type).toBe("ClientVersionRequired");
    // The screen tells a server that is moving from one that has moved, and
    // leads to other workspaces, which may still run 1.x.
    expect(screen.props).toMatchObject({
      serverVersion: "1.9.2",
      onSwitchServer: expect.any(Function),
    });
  });

  it("tells a phone that is too old once the server has moved", () => {
    const minimum = { minClientVersion: "2.0.0", recommendedClientVersion: null };
    const session = SESSIONS["signed out or expired"];
    system.version = "17.7";
    state.config = { ...config(minimum), version: "2.0.0" };
    expect(gate(session).props).toMatchObject({ needs: "iOS 18", address: ADDRESS });
    state.config = config(minimum);
    expect(gate(session).props).toMatchObject({ needs: null });
    system.version = "18.0";
    state.config = { ...config(minimum), version: "2.0.0" };
    expect(gate(session).props).toMatchObject({ needs: null });
  });

  it("does not block on a recommendation", () => {
    state.config = config({ minClientVersion: null, recommendedClientVersion: "2.0.0" });
    for (const session of Object.values(SESSIONS)) {
      expect(gate(session).type).not.toBe("ClientVersionRequired");
    }
  });
});
