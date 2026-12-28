import { bridgePhase } from "@aulora/core";
import { Text } from "@aulora/ui-web";
import { useQuery } from "convex/react";
import { api } from "../../../../packages/convex/convex/_generated/api";
import { RecoveryButton } from "./RecoveryButton";

/** Explains why calls or messages stopped while an operator moves the server to 2.0. */
export function ServerMoveNotice() {
  const phase = bridgePhase(useQuery(api.server.publicConfig, {}));
  if (phase === "open") return null;
  return (
    <div
      role="status"
      data-testid="server-move-notice"
      className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 border-b border-border bg-surface-2 px-4 py-2"
    >
      <Text size="sm">
        {phase === "draining"
          ? "This server is about to move to Aulora 2.0. Calls are paused. Please finish sending now."
          : "This server is moving to Aulora 2.0. You can read, but new messages stay on this device."}
      </Text>
      {phase === "frozen" && <RecoveryButton />}
    </div>
  );
}
