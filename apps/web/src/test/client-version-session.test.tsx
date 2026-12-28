import type { ServerProfile } from "@aulora/core";
import { act, render, screen } from "@testing-library/react";
import type { ConvexReactClient } from "convex/react";
import { getFunctionName } from "convex/server";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { GuestCallPage } from "../components/guest/GuestCallPage";
import { SessionGate } from "../components/SessionGate";

/** The 2.0 cutover sets the minimum to 2.0.0. No session state may bypass it. */

const PROFILE: ServerProfile = {
  id: "https://chat.example.com",
  baseUrl: "https://chat.example.com",
  name: "Acme",
  iconSeed: "acme",
  version: "1.9.1",
  apiVersion: 1,
  convexUrl: "https://chat.example.com",
  siteUrl: "https://chat.example.com",
  auth: { local: { enabled: true, signup: true }, providers: [] },
  addedAt: 0,
};

const harness = vi.hoisted(() => ({ config: undefined as unknown }));

vi.mock("convex/react", () => ({
  ConvexProvider: ({ children }: { readonly children: ReactNode }) => children,
  useQuery: (reference: Parameters<typeof getFunctionName>[0]) =>
    getFunctionName(reference) === "server:publicConfig" ? harness.config : undefined,
  useConvexAuth: () => ({ isLoading: false, isAuthenticated: false, isRefreshing: false }),
  useAction: () => vi.fn(),
  useMutation: () => vi.fn(),
}));

vi.mock("../lib/use-server-recovery", () => ({
  useServerRecovery: (_profile: unknown, onRetry: () => void) => ({
    recovery: { onRetry, onSwitchServer: () => undefined },
    switchServer: () => undefined,
  }),
}));

vi.mock("../components/chat/ChatSessionShell", () => ({
  ChatSessionShell: () => <div>Signed in</div>,
}));

vi.mock("../components/MembershipGate", () => ({
  MembershipGate: ({ children }: { readonly children: ReactNode }) => children,
}));

const CONNECTION = {
  retry: vi.fn(),
  stuck: vi.fn(),
  healthy: vi.fn(),
  attempts: () => 0,
  dispose: vi.fn(),
};

const CLIENT = {
  subscribeToConnectionState: () => () => undefined,
  query: vi.fn(() => Promise.resolve(null)),
} as unknown as ConvexReactClient;

const USER = { id: "u1", name: "Ada", email: "ada@example.com" };

const SESSIONS = {
  "signed in": { data: { user: USER }, error: null, isPending: false },
  "signed out": { data: null, error: null, isPending: false },
  "still loading": { data: null, error: null, isPending: true },
  expired: { data: null, error: { status: 401, message: "Unauthorized" }, isPending: false },
  unreachable: { data: null, error: { status: 503, message: "Unavailable" }, isPending: false },
};

function config(clientVersion: object) {
  return { setupRequired: false, version: "1.9.1", features: {}, clientVersion };
}

function renderGate(session: object) {
  const refetch = () => Promise.resolve();
  return render(
    <SessionGate
      profile={PROFILE}
      authClient={{ useSession: () => ({ ...session, refetch }) } as never}
      client={CLIENT}
      connection={CONNECTION}
    />,
  );
}

beforeEach(() => {
  localStorage.clear();
  vi.clearAllMocks();
});

describe("AULORA_MIN_CLIENT_VERSION=2.0.0", () => {
  it.each(Object.entries(SESSIONS))("shows the update screen when %s", async (_name, session) => {
    harness.config = config({ minClientVersion: "2.0.0", recommendedClientVersion: null });
    renderGate(session);
    await act(async () => undefined);
    expect(screen.getByTestId("client-update-required")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Export unsent messages" })).toBeInTheDocument();
    // Another saved workspace may still run 1.x, so nobody may be stuck here.
    expect(screen.getByRole("button", { name: "Use a different server" })).toBeInTheDocument();
    // An expired login must not start a reconnect loop behind the screen.
    expect(CONNECTION.retry).not.toHaveBeenCalled();
  });

  it("blocks a guest page that is too old", () => {
    harness.config = config({ minClientVersion: "2.0.0", recommendedClientVersion: null });
    render(<GuestCallPage client={CLIENT} convexUrl="https://chat.example.com" linkToken={null} />);
    expect(screen.getByRole("button", { name: "Reload to update" })).toBeInTheDocument();
  });
});

describe("AULORA_RECOMMENDED_CLIENT_VERSION", () => {
  it("keeps the workspace usable and shows the notice", async () => {
    harness.config = config({ minClientVersion: null, recommendedClientVersion: "1.99.0" });
    renderGate(SESSIONS["signed in"]);
    await act(async () => undefined);
    expect(screen.getByTestId("client-version-notice")).toBeInTheDocument();
    expect(screen.queryByTestId("client-update-required")).not.toBeInTheDocument();
  });
});
