import { useEffect, useRef } from "react";
import { applySinkId, createOutputGain, type OutputGain } from "../lib/voice/media";

/** Hidden audio elements for every remote participant, honouring the speaker choice. */
export function RemoteAudio({
  streams,
  deafened,
  outputDeviceId,
  outputVolume,
}: {
  readonly streams: ReadonlyMap<string, MediaStream>;
  readonly deafened: boolean;
  readonly outputDeviceId: string | null;
  readonly outputVolume: number;
}) {
  return (
    <>
      {[...streams.entries()].map(([userId, stream]) => (
        <RemoteAudioElement
          key={userId}
          stream={stream}
          deafened={deafened}
          outputDeviceId={outputDeviceId}
          outputVolume={outputVolume}
        />
      ))}
    </>
  );
}

/**
 * Identifies the audio a stream carries, so the element can follow it. The
 * peer mesh publishes a participant's stream as soon as the connection is
 * created and adds the received tracks to it later; script-added tracks fire
 * no `addtrack` event, so the identity has to be read on every render (the
 * engine re-renders after each track arrives).
 */
function audioTracksKey(stream: MediaStream): string {
  return stream
    .getAudioTracks()
    .map((track) => track.id)
    .join(",");
}

function RemoteAudioElement({
  stream,
  deafened,
  outputDeviceId,
  outputVolume,
}: {
  readonly stream: MediaStream;
  readonly deafened: boolean;
  readonly outputDeviceId: string | null;
  readonly outputVolume: number;
}) {
  const ref = useRef<HTMLAudioElement | null>(null);
  const boostRef = useRef<{ readonly gain: OutputGain | null; readonly audio: string } | null>(
    null,
  );
  const audio = audioTracksKey(stream);

  // Bound only once the stream carries audio, and bound again whenever that
  // audio changes. Chromium never starts an element whose MediaStream had no
  // audio when it was assigned, even after a track is added to that stream, so
  // binding the still-empty stream of a new peer left the call silent.
  useEffect(() => {
    const element = ref.current;
    if (element === null || audio.length === 0) {
      return;
    }
    element.srcObject = stream;
    void element.play().catch(() => undefined);
    return () => {
      element.srcObject = null;
    };
  }, [stream, audio]);

  useEffect(() => {
    if (ref.current !== null) {
      void applySinkId(ref.current, outputDeviceId);
    }
  }, [outputDeviceId]);

  // Past unity the element's `volume` cannot go, so route through a WebAudio
  // gain instead; at or below unity the element plays directly and keeps the
  // chosen output device. The gain reads the audio tracks the stream has when
  // it is built (and WebAudio refuses a stream with none), so it waits for the
  // audio and is rebuilt when that changes.
  useEffect(() => {
    const element = ref.current;
    if (element === null) {
      return;
    }
    if (outputVolume <= 1 || audio.length === 0) {
      boostRef.current?.gain?.stop();
      boostRef.current = null;
      element.volume = Math.min(1, Math.max(0, outputVolume));
      return;
    }
    element.volume = 1;
    if (boostRef.current?.audio === audio) {
      boostRef.current.gain?.setVolume(outputVolume);
      return;
    }
    boostRef.current?.gain?.stop();
    boostRef.current = { gain: createOutputGain(stream, outputVolume), audio };
  }, [outputVolume, stream, audio]);

  useEffect(
    () => () => {
      boostRef.current?.gain?.stop();
      boostRef.current = null;
    },
    [],
  );

  return <audio ref={ref} autoPlay playsInline muted={deafened} className="hidden" />;
}
