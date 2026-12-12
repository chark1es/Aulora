import { callAloneTimeoutLabel } from "@aulora/core";
import { useEffect } from "react";
import { useVoice } from "../../providers/VoiceProvider";
import { CallToast } from "./CallToast";

/** How long the disconnect notice stays before it fades out on its own. */
const NOTICE_TIMEOUT_MS = 12_000;

/**
 * A non-blocking notice after the server disconnected this device for being
 * alone in a call. It is deliberately outside the call surfaces: the call UI is
 * already gone by the time it appears, and the person may still be in another
 * conversation. A close button and a timed dismissal keep it out of the way.
 */
export function CallEndedNotice() {
  const voice = useVoice();
  const notice = voice.endedNotice;
  const dismiss = voice.dismissEndedNotice;

  useEffect(() => {
    if (notice === null) {
      return;
    }
    const timer = setTimeout(dismiss, NOTICE_TIMEOUT_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [notice, dismiss]);

  if (notice === null) {
    return null;
  }

  return (
    <CallToast icon="timer" onDismiss={dismiss}>
      You were disconnected because you were alone in the call for{" "}
      {callAloneTimeoutLabel(notice.timeoutSeconds)}.
    </CallToast>
  );
}
