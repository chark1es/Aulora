import { Button } from "@aulora/ui-native";
import { useState } from "react";
import { RecoverySheet } from "./RecoverySheet";

/**
 * Opens the export of unsent messages. It needs no session and no server, so the
 * update, connect and connection-error screens can all offer it.
 */
export function RecoveryButton() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        variant="ghost"
        onPress={() => {
          setOpen(true);
        }}
      >
        Export unsent messages
      </Button>
      <RecoverySheet
        visible={open}
        onClose={() => {
          setOpen(false);
        }}
      />
    </>
  );
}
