/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import {
  type ClientVersionPolicy,
  type ClientVersionState,
  clientVersionState,
  majorMove,
  NEXT_APPS_PAGE,
  userFacingError,
} from "@aulora/core";
import { Button, Card, Icon, Text } from "@aulora/ui-web";
import { useQuery } from "convex/react";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { api } from "../../../../packages/convex/convex/_generated/api";
import { CLIENT_VERSION } from "../lib/client-version";
import {
  checkDesktopUpdate,
  type DesktopUpdateStatus,
  downloadDesktopUpdate,
  installDesktopUpdate,
  isDesktop,
  openExternal,
} from "../lib/desktop";

import {
  ConnectionRecoveryActions,
  type ConnectionRecoveryActionsProps,
} from "./ConnectionRecoveryActions";
import { RecoveryButton } from "./RecoveryButton";

const DISMISSED_KEY = "aulora:client-version-dismissed";

/** The server’s advertised compatibility policy, or `null` while it loads. */
// eslint-disable-next-line @typescript-eslint/no-redundant-type-constituents -- `ClientVersionPolicy` comes from @aulora/core, which this linter cannot resolve
export function useClientVersionPolicy(): ClientVersionPolicy | null {
  const config = useQuery(api.server.publicConfig, {});
  if (config === undefined) {
    return null;
  }
  return {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- absent on servers from before this release
    minClientVersion: config.clientVersion?.minClientVersion ?? null,
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- absent on servers from before this release
    recommendedClientVersion: config.clientVersion?.recommendedClientVersion ?? null,
  };
}

/**
 * The connected server’s version when it is older than this client can talk to,
 * otherwise `null` (also while the config loads). Servers from before this
 * release never send `features`, and the shell relies on the queries that
 * arrived with it, so such a server would break the app instead of degrading.
 * New clients keep working against new servers and old clients against new
 * servers; only this newer-client-than-server pairing needs the screen.
 */
export function useOutdatedServer(): { readonly version: string } | null {
  const config = useQuery(api.server.publicConfig, {});
  if (config === undefined || config.features !== undefined) {
    return null;
  }
  return { version: config.version };
}

/**
 * Runs the platform’s update path: the signed desktop updater or a reload.
 * `needs` names the system that the next major version asks for if this
 * computer’s is older. It is known before anybody presses a button.
 */
function useClientUpdateAction(nextMajor = false) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [needs, setNeeds] = useState<string | null>(null);
  useEffect(() => {
    if (!nextMajor || !isDesktop()) return undefined;
    let shown = true;
    void checkDesktopUpdate(nextMajor).then((status) => {
      if (shown) setNeeds(status?.needs ?? null);
    });
    return () => {
      shown = false;
    };
  }, [nextMajor]);
  const run = useCallback(async () => {
    setError(null);
    if (!isDesktop()) {
      globalThis.location.reload();
      return;
    }
    setBusy(true);
    try {
      const status = await checkDesktopUpdate(nextMajor);
      if (status?.needs !== undefined) {
        setNeeds(status.needs);
        return;
      }
      if (status?.updateAvailable !== true) {
        setError(nextMajor ? NEXT_MAJOR_FAILED : unavailableReason(status));
        return;
      }
      await downloadDesktopUpdate(nextMajor);
      await installDesktopUpdate();
    } catch (cause) {
      setError(nextMajor ? NEXT_MAJOR_FAILED : userFacingError(cause));
    } finally {
      setBusy(false);
    }
  }, [nextMajor]);
  return { busy, error, needs, run, desktop: isDesktop() };
}

const NEXT_MAJOR_FAILED = "This app couldn’t update itself. Get Aulora 2 from its page instead.";

function unavailableReason(status: DesktopUpdateStatus | null): string {
  if (status === null) return "Update status is unavailable. Check again later.";
  return status.error ?? "No newer desktop build is published for this platform yet.";
}

function versionLabel(version: string | null | undefined): string {
  return version === null || version === undefined || version.trim().length === 0
    ? "a newer release"
    : `v${version}`;
}

/** How the running client identifies itself in update copy. */
const RUNNING_VERSION =
  CLIENT_VERSION === "0.0.0-dev" ? "a development build" : `v${CLIENT_VERSION}`;

/**
 * Hard gate for a client older than the server’s minimum supported version.
 * The server still validates everything it is told; this screen only keeps an
 * outdated build from silently talking to an incompatible backend.
 *
 * A server that moves to the next major version asks for its app before it has
 * moved. Until then there is nothing to update to, and the operator may go back.
 *
 * A computer that is too old for that app keeps this one. `address` is the
 * workspace’s, for opening it in a browser instead.
 */
export function ClientVersionRequired({
  policy,
  serverVersion,
  address,
  onSwitchServer,
}: {
  readonly policy: ClientVersionPolicy;
  readonly serverVersion?: string | undefined;
  readonly address?: string | undefined;
  readonly onSwitchServer?: (() => void) | undefined;
}) {
  const move = majorMove(CLIENT_VERSION, policy, serverVersion);
  const action = useClientUpdateAction(move === "ready");
  const switchServer = onSwitchServer !== undefined && (
    <Button variant="ghost" onClick={onSwitchServer}>
      Use a different server
    </Button>
  );
  if (move === "waiting") {
    return (
      <div className="pane flex flex-1 flex-col items-center justify-center gap-4 px-6 text-center">
        <Card
          className="flex w-full max-w-md flex-col gap-4 p-6"
          data-testid="client-update-required"
        >
          <div className="flex flex-col gap-1.5">
            <Text size="lg" className="font-semibold">
              This server is moving
            </Text>
            <Text tone="muted" size="sm">
              It moves to Aulora {versionLabel(policy.minClientVersion)} and can’t be used until
              that is done. You can get the new version here afterwards.
            </Text>
          </div>
          {switchServer}
          <RecoveryButton />
        </Card>
      </div>
    );
  }
  if (action.needs !== null) {
    return (
      <NextAppTooNew needs={action.needs} address={address}>
        {switchServer}
      </NextAppTooNew>
    );
  }
  return (
    <div className="pane flex flex-1 flex-col items-center justify-center gap-4 px-6 text-center">
      <Card
        className="flex w-full max-w-md flex-col gap-4 p-6"
        data-testid="client-update-required"
      >
        <div className="flex flex-col gap-1.5">
          <Text size="lg" className="font-semibold">
            Update required
          </Text>
          <Text tone="muted" size="sm">
            This workspace needs Aulora {versionLabel(policy.minClientVersion)} or newer. You are
            running {RUNNING_VERSION}.
          </Text>
          <Text tone="muted" size="sm">
            Update before signing in so your messages and calls stay compatible with the server.
          </Text>
          <Text tone="muted" size="sm">
            Drafts and unsent messages on this device don’t move to the new version. Export them
            first.
          </Text>
          {move === "ready" && action.desktop && (
            <Text tone="muted" size="sm">
              Aulora 2 works only with servers that have moved. Open your other workspaces in a
              browser until they have.
            </Text>
          )}
        </div>
        {action.error !== null && (
          <Text tone="danger" size="sm" role="alert">
            {action.error}
          </Text>
        )}
        <Button loading={action.busy} onClick={() => void action.run()}>
          {action.desktop ? "Update now" : "Reload to update"}
        </Button>
        {move === "ready" && action.desktop && action.error !== null && (
          <Button
            variant="ghost"
            onClick={() => {
              openExternal(NEXT_APPS_PAGE);
            }}
          >
            Get Aulora 2
          </Button>
        )}
        {switchServer}
        <RecoveryButton />
      </Card>
    </div>
  );
}

/** Shown when the server has moved and its app doesn’t run on this computer. */
function NextAppTooNew({
  needs,
  address,
  children,
}: {
  readonly needs: string;
  readonly address: string | undefined;
  readonly children: ReactNode;
}) {
  return (
    <div className="pane flex flex-1 flex-col items-center justify-center gap-4 px-6 text-center">
      <Card className="flex w-full max-w-md flex-col gap-4 p-6" data-testid="next-app-too-new">
        <div className="flex flex-col gap-1.5">
          <Text size="lg" className="font-semibold">
            This computer is too old for Aulora 2
          </Text>
          <Text tone="muted" size="sm">
            This workspace has moved to Aulora 2. The app for it needs {needs} or newer, so this one
            stays as it is. Open the workspace in an up-to-date browser instead.
          </Text>
          <Text tone="muted" size="sm">
            Workspaces that haven’t moved still open here. Drafts and unsent messages stay on this
            device. You can export them.
          </Text>
        </div>
        {address !== undefined && (
          <Button
            onClick={() => {
              openExternal(address);
            }}
          >
            Open in browser
          </Button>
        )}
        {children}
        <RecoveryButton />
      </Card>
    </div>
  );
}

/**
 * Shown when this app is newer than the server it is connected to. The fix is
 * on the server, so the person is told who has to act and can switch or remove
 * the workspace instead of being left on a broken screen.
 */
export function ServerUpdateRequired({
  serverVersion,
  recovery,
}: {
  readonly serverVersion: string;
  readonly recovery: ConnectionRecoveryActionsProps;
}) {
  return (
    <div className="pane flex flex-1 flex-col items-center justify-center gap-4 px-6 text-center">
      <Card
        className="flex w-full max-w-md flex-col gap-4 p-6"
        data-testid="server-update-required"
      >
        <div className="flex flex-col gap-1.5">
          <Text size="lg" className="font-semibold">
            This server needs an update
          </Text>
          <Text tone="muted" size="sm">
            The server runs Aulora {versionLabel(serverVersion)}, which is older than this app (
            {RUNNING_VERSION}). Ask a workspace administrator to update the server, then reconnect.
          </Text>
        </div>
        <ConnectionRecoveryActions {...recovery} />
      </Card>
    </div>
  );
}

function readDismissed(): string | null {
  try {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- storage is absent when the browser disables it
    return globalThis.localStorage?.getItem(DISMISSED_KEY) ?? null;
  } catch {
    return null;
  }
}

function persistDismissed(version: string): void {
  try {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- storage is absent when the browser disables it
    globalThis.localStorage?.setItem(DISMISSED_KEY, version);
  } catch {
    // Storage can be disabled; the banner simply returns on the next visit.
  }
}

/**
 * Non-blocking recommendation. Dismissal is keyed by the recommended version,
 * so a later recommendation reappears, but the same one stays dismissed.
 */
export function ClientVersionNotice({
  recommendedVersion,
}: {
  readonly recommendedVersion: string | null | undefined;
}) {
  const [dismissed, setDismissed] = useState(readDismissed);
  const action = useClientUpdateAction();
  if (recommendedVersion === null || recommendedVersion === undefined) {
    return null;
  }
  const state: ClientVersionState = clientVersionState(CLIENT_VERSION, {
    recommendedClientVersion: recommendedVersion,
  });
  if (state !== "recommended" || dismissed === recommendedVersion) {
    return null;
  }
  return (
    <div className="desktop-titlebar-offset pointer-events-none fixed inset-x-0 z-40 flex justify-center px-3">
      <Card
        className="pointer-events-auto flex w-full max-w-md items-center gap-3 p-4 shadow-popup"
        data-testid="client-version-notice"
        role="status"
      >
        <Icon name="download" size={16} />
        <Text size="sm" className="min-w-0 flex-1">
          Aulora {versionLabel(recommendedVersion)} is available. You are running {RUNNING_VERSION}.
        </Text>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            persistDismissed(recommendedVersion);
            setDismissed(recommendedVersion);
          }}
        >
          Later
        </Button>
        <Button size="sm" loading={action.busy} onClick={() => void action.run()}>
          {action.desktop ? "Update" : "Reload"}
        </Button>
      </Card>
    </div>
  );
}
