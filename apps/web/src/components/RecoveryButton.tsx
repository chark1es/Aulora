import { Button } from "@aulora/ui-web";
import { lazy, Suspense, useState } from "react";

const RecoveryDialog = lazy(() => import("./RecoveryDialog"));

/**
 * Opens the export of unsent messages. It needs no session, no server and no
 * router, so the update, connect and connection-error screens can all offer it.
 */
export function RecoveryButton() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        size="md"
        variant="ghost"
        onClick={() => {
          setOpen(true);
        }}
      >
        Export unsent messages
      </Button>
      {open && (
        <Suspense fallback={null}>
          <RecoveryDialog
            onClose={() => {
              setOpen(false);
            }}
          />
        </Suspense>
      )}
    </>
  );
}
