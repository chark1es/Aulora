import { render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RemoteAudio } from "../providers/voice-remote-audio";

/**
 * A peer's stream as the mesh publishes it: created with the connection, with
 * the received tracks added later by script (which fires no `addtrack`).
 */
class FakeStream {
  private readonly tracks: MediaStreamTrack[] = [];

  addTrack(track: MediaStreamTrack): void {
    this.tracks.push(track);
  }

  removeTrack(track: MediaStreamTrack): void {
    this.tracks.splice(this.tracks.indexOf(track), 1);
  }

  getAudioTracks(): MediaStreamTrack[] {
    return this.tracks.filter((track) => track.kind === "audio");
  }

  getTracks(): MediaStreamTrack[] {
    return [...this.tracks];
  }
}

function audioTrack(id: string): MediaStreamTrack {
  return { id, kind: "audio" } as MediaStreamTrack;
}

/** Every `srcObject` assignment, with how many audio tracks the stream had then. */
let bindings: { readonly stream: unknown; readonly audioTracks: number }[] = [];
let play: ReturnType<typeof vi.fn<() => Promise<void>>>;

beforeEach(() => {
  bindings = [];
  const values = new WeakMap<HTMLMediaElement, unknown>();
  Object.defineProperty(HTMLMediaElement.prototype, "srcObject", {
    configurable: true,
    get(this: HTMLMediaElement) {
      return values.get(this) ?? null;
    },
    set(this: HTMLMediaElement, value: unknown) {
      values.set(this, value);
      bindings.push({
        stream: value,
        audioTracks: value instanceof FakeStream ? value.getAudioTracks().length : 0,
      });
    },
  });
  play = vi.fn(async (): Promise<void> => undefined);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(play);
});

afterEach(() => {
  Reflect.deleteProperty(HTMLMediaElement.prototype, "srcObject");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function renderAudio(streams: ReadonlyMap<string, MediaStream>, outputVolume = 1) {
  return render(
    <RemoteAudio
      streams={streams}
      deafened={false}
      outputDeviceId={null}
      outputVolume={outputVolume}
    />,
  );
}

/** The streams bound to an element, ignoring the `null` that unbinds it. */
function bound() {
  return bindings.filter((binding) => binding.stream !== null);
}

describe("RemoteAudio", () => {
  it("plays a peer whose audio arrives after its stream was published", () => {
    const stream = new FakeStream();
    const streams = new Map([["peer", stream as unknown as MediaStream]]);
    // The mesh publishes the stream when it creates the connection, before
    // the remote description brings any track.
    const view = renderAudio(streams);
    stream.addTrack(audioTrack("a1"));
    // The engine re-renders after `ontrack` with the same stream object.
    view.rerender(
      <RemoteAudio streams={streams} deafened={false} outputDeviceId={null} outputVolume={1} />,
    );

    const element = view.container.querySelector("audio") as HTMLAudioElement;
    expect(element.srcObject).toBe(stream);
    // Chromium never starts an element whose stream had no audio when it was
    // assigned, so every binding must happen once the audio is there.
    expect(bound().length).toBeGreaterThan(0);
    expect(bound().every((binding) => binding.audioTracks > 0)).toBe(true);
    expect(play).toHaveBeenCalledTimes(1);
  });

  it("binds again when the peer's audio track is replaced", () => {
    const stream = new FakeStream();
    const first = audioTrack("a1");
    stream.addTrack(first);
    const streams = new Map([["peer", stream as unknown as MediaStream]]);
    const view = renderAudio(streams);
    expect(play).toHaveBeenCalledTimes(1);

    stream.removeTrack(first);
    stream.addTrack(audioTrack("a2"));
    view.rerender(
      <RemoteAudio streams={streams} deafened={false} outputDeviceId={null} outputVolume={1} />,
    );

    expect(bound()).toHaveLength(2);
    expect(play).toHaveBeenCalledTimes(2);
  });

  it("waits for audio before boosting a peer past unity", () => {
    const sources: unknown[] = [];
    vi.stubGlobal(
      "AudioContext",
      class {
        readonly currentTime = 0;
        readonly destination = {};
        // Like WebAudio, refuse a stream that has no audio track yet.
        createMediaStreamSource(stream: FakeStream) {
          if (stream.getAudioTracks().length === 0) {
            throw new DOMException("The stream has no audio track", "InvalidStateError");
          }
          sources.push(stream);
          return { connect: () => undefined, disconnect: () => undefined };
        }
        createGain() {
          return {
            gain: { value: 1, setTargetAtTime: () => undefined },
            connect: () => undefined,
            disconnect: () => undefined,
          };
        }
        resume() {
          return Promise.resolve();
        }
        close() {
          return Promise.resolve();
        }
      },
    );
    const stream = new FakeStream();
    const streams = new Map([["peer", stream as unknown as MediaStream]]);
    const view = renderAudio(streams, 1.5);
    const element = view.container.querySelector("audio") as HTMLAudioElement;
    expect(element.volume).toBe(1);
    expect(sources).toHaveLength(0);

    stream.addTrack(audioTrack("a1"));
    view.rerender(
      <RemoteAudio streams={streams} deafened={false} outputDeviceId={null} outputVolume={1.5} />,
    );
    expect(sources).toEqual([stream]);
  });
});
