import { canViewTranscripts } from "@aulora/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { requestOpenTranscript } from "../../lib/transcription/transcript-navigation";
import { nextTranscriptionEnd } from "../../lib/transcription/transcription-end";
import { useVoice } from "../../providers/VoiceProvider";
import { CallToast } from "./CallToast";

/** How long the notice stays before it fades out on its own. */
const NOTICE_TIMEOUT_MS = 15_000;

/**
 * A non-blocking toast when the transcription of the call this device is in
 * ends, with a shortcut to the finished transcript. Like `CallEndedNotice` it
 * lives outside the call surfaces, because the call UI may already be gone.
 */
export function TranscriptionEndedNotice() {
  const voice = useVoice();
  const allowed = canViewTranscripts(voice.permissions, voice.addons.transcription);
  const trackedRef = useRef<string | null>(null);
  const shownRef = useRef<Set<string>>(new Set());
  const [ended, setEnded] = useState<string | null>(null);

  const call = voice.call;
  const transcribing = call?.transcribing === true;
  const sessionId = call?.transcriptionSessionId ?? null;
  const inCall = call !== null;

  useEffect(() => {
    const step = nextTranscriptionEnd(
      trackedRef.current,
      inCall ? { transcribing, sessionId } : null,
    );
    trackedRef.current = step.tracked;
    if (step.ended !== null && !shownRef.current.has(step.ended)) {
      shownRef.current.add(step.ended);
      setEnded(step.ended);
    }
  }, [inCall, transcribing, sessionId]);

  const dismiss = useCallback(() => {
    setEnded(null);
  }, []);

  if (ended === null || !allowed) {
    return null;
  }
  return (
    <EndedToast
      key={ended}
      onDismiss={dismiss}
      onView={() => {
        requestOpenTranscript(ended);
        dismiss();
      }}
    />
  );
}

export function EndedToast({
  onView,
  onDismiss,
}: {
  readonly onView: () => void;
  readonly onDismiss: () => void;
}) {
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const paused = hovered || focused;
  useEffect(() => {
    if (paused) {
      return;
    }
    const timer = setTimeout(onDismiss, NOTICE_TIMEOUT_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [paused, onDismiss]);

  return (
    <CallToast
      icon="message"
      onDismiss={onDismiss}
      onMouseEnter={() => {
        setHovered(true);
      }}
      onMouseLeave={() => {
        setHovered(false);
      }}
      onFocus={() => {
        setFocused(true);
      }}
      onBlur={() => {
        setFocused(false);
      }}
      action={
        <button
          type="button"
          className="rounded-lg bg-accent-soft px-2.5 py-1.5 text-xs font-semibold text-accent-text transition-colors hover:bg-accent/20"
          onClick={onView}
        >
          View transcript
        </button>
      }
    >
      <strong className="font-semibold">Transcription ended</strong>
    </CallToast>
  );
}
