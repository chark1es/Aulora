import {
  type NoiseSuppressionLevel,
  noiseSuppressionFlags,
  noiseSuppressionLevel,
} from "@aulora/core";
import { Button, SegmentedControl, Text } from "@aulora/ui-web";
import { useEffect, useId, useRef, useState } from "react";
import {
  deleteHushModel,
  downloadHushModel,
  HUSH_MODEL_SIZE_LABEL,
  type HushModelStatus,
  hushModelStatus,
  subscribeHushModel,
} from "../../lib/voice/hush-model";
import {
  enhancedNoiseSuppressionAvailable,
  voiceIsolationSupported,
} from "../../lib/voice/mic-pipeline";
import { useVoice } from "../../providers/VoiceProvider";

function describe(level: NoiseSuppressionLevel): string {
  switch (level) {
    case "off":
      return "Sends your microphone as it is.";
    case "standard":
      return "Your browser reduces steady background hum and fans.";
    case "enhanced":
      return "A small AI model removes keyboard clatter, fans, traffic and other room noise while keeping your voice. Uses a little more processing power.";
    case "voiceIsolation":
      return "Removes background noise and other voices near you. Runs on this device. It works at a lower audio quality, so your voice may sound slightly less crisp.";
  }
}

const LEVEL_NAMES: Record<NoiseSuppressionLevel, string> = {
  off: "Off",
  standard: "Standard",
  enhanced: "Enhanced",
  voiceIsolation: "Voice isolation",
};

/** The download panel: closed, asking, fetching, or failed with a way to retry. */
type Panel =
  | { readonly kind: "closed" }
  | { readonly kind: "consent" }
  | { readonly kind: "downloading"; readonly progress: number }
  | { readonly kind: "error"; readonly message: string };

const CLOSED: Panel = { kind: "closed" };

/** How long the stored model may take to report before the control opens up. */
const STATUS_TIMEOUT_MS = 5000;

function ProgressBar({ value }: { readonly value: number }) {
  const percent = Math.round(value * 100);
  return (
    <div
      role="progressbar"
      aria-label="Downloading the Voice isolation model"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent}
      className="h-1.5 w-full overflow-hidden rounded-full bg-surface-3"
    >
      <div
        className="h-full rounded-full bg-accent transition-[width]"
        style={{ width: `${percent}%` }}
      />
    </div>
  );
}

/** Off, the browser’s built-in suppression, the on-device AI denoiser, or Voice isolation. */
export function NoiseSuppressionSetting() {
  const voice = useVoice();
  const { settings } = voice;
  const [available, setAvailable] = useState<boolean | null>(null);
  const [model, setModel] = useState<HushModelStatus | null>(null);
  const [panel, setPanel] = useState<Panel>(CLOSED);
  const [blocked, setBlocked] = useState(false);
  const [removeFailed, setRemoveFailed] = useState(false);
  const download = useRef<AbortController | null>(null);
  const consentPanel = useRef<HTMLFieldSetElement | null>(null);
  const root = useRef<HTMLDivElement | null>(null);
  const segments = useRef<HTMLDivElement | null>(null);
  const removeRow = useRef<HTMLDivElement | null>(null);
  // Set when the panel closes by its own action, so focus is not left on a
  // button that has just unmounted.
  const returnFocus = useRef<"selected" | "chosen" | null>(null);
  // Set after a successful removal, so focus is not left on the button that unmounted.
  const focusAfterRemove = useRef(false);
  // Set once this control downloads or removes the model.
  const modelChanged = useRef(false);
  const consentHeading = useId();
  const supported = voiceIsolationSupported();
  const level = noiseSuppressionLevel(settings);
  // The level as of the latest render, for work that finishes later.
  const levelRef = useRef(level);
  levelRef.current = level;

  // Focus only moves when it is still ours: inside this control, or lost to the page.
  const focusIsOurs = () => {
    const active = document.activeElement;
    return active === null || active === document.body || root.current?.contains(active) === true;
  };

  useEffect(() => {
    let cancelled = false;
    void enhancedNoiseSuppressionAvailable().then((result) => {
      if (!cancelled) {
        setAvailable(result);
      }
    });
    // Never leave the control inert: a slow store counts as no model for now,
    // and the real answer replaces that when it arrives.
    const timer = setTimeout(() => {
      if (!cancelled) {
        setModel((current) => current ?? "missing");
      }
    }, STATUS_TIMEOUT_MS);
    void hushModelStatus()
      // An unreadable store counts as no model.
      .catch((): HushModelStatus => "missing")
      .then((result) => {
        clearTimeout(timer);
        // A download or removal since then knows better than this read.
        if (!cancelled && !modelChanged.current) {
          setModel(result);
        }
      });
    // The stored model can change behind the settings' back (an evicted cache).
    // Unlike the first read, this one is newer than any download or removal here.
    const unsubscribe = subscribeHushModel(() => {
      void hushModelStatus()
        .catch((): HushModelStatus => "missing")
        .then((result) => {
          if (!cancelled) {
            setModel(result);
          }
        });
    });
    return () => {
      cancelled = true;
      clearTimeout(timer);
      unsubscribe();
      download.current?.abort();
    };
  }, []);

  const consentOpen = panel.kind === "consent";
  useEffect(() => {
    // Move focus to the consent panel so a screen reader announces it.
    if (consentOpen) {
      consentPanel.current?.focus();
    }
  }, [consentOpen]);

  const downloading = panel.kind === "downloading";
  // biome-ignore lint/correctness/useExhaustiveDependencies: the focus helpers only read refs
  useEffect(() => {
    // The Download button unmounts when the download starts; keep Cancel one Tab away.
    if (downloading && focusIsOurs()) {
      consentPanel.current?.focus();
    }
  }, [downloading]);

  const focusSegment = (mode: "selected" | "chosen") => {
    if (!focusIsOurs()) {
      return;
    }
    const radios = segments.current;
    // After a download the new level is the one just chosen, even if the
    // settings have not caught up yet.
    const target =
      (mode === "chosen"
        ? radios?.querySelector<HTMLElement>('input[type="radio"][value="voiceIsolation"]')
        : null) ??
      radios?.querySelector<HTMLElement>('input[type="radio"]:checked') ??
      removeRow.current?.querySelector<HTMLElement>("button");
    target?.focus();
  };

  const panelClosed = panel.kind === "closed";
  // biome-ignore lint/correctness/useExhaustiveDependencies: the focus helpers only read refs
  useEffect(() => {
    const mode = returnFocus.current;
    if (!panelClosed || mode === null) {
      return;
    }
    returnFocus.current = null;
    focusSegment(mode);
  }, [panelClosed]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: the focus helpers only read refs
  useEffect(() => {
    if (model === "missing" && focusAfterRemove.current) {
      focusAfterRemove.current = false;
      focusSegment("selected");
    }
  }, [model]);

  const apply = (next: NoiseSuppressionLevel) =>
    void voice.updateSettings(noiseSuppressionFlags(next));

  const select = (next: NoiseSuppressionLevel) => {
    if (next === "voiceIsolation" && panel.kind === "downloading") {
      // Already downloading for this choice; selecting it again must not cancel.
      return;
    }
    if (next === "voiceIsolation" && model === null) {
      // Whether the model is already here is still being checked; asking for
      // consent now could ask for a download that is not needed.
      return;
    }
    download.current?.abort();
    setBlocked(false);
    setRemoveFailed(false);
    if (next !== "voiceIsolation" || model === "ready") {
      setPanel(CLOSED);
      apply(next);
    } else if (supported) {
      setPanel({ kind: "consent" });
    } else {
      setPanel(CLOSED);
      setBlocked(true);
    }
  };

  const startDownload = async () => {
    const controller = new AbortController();
    download.current = controller;
    setPanel({ kind: "downloading", progress: 0 });
    try {
      await downloadHushModel((progress) => {
        if (!controller.signal.aborted) {
          setPanel({ kind: "downloading", progress });
        }
      }, controller.signal);
    } catch (error) {
      if (!controller.signal.aborted) {
        setPanel({
          kind: "error",
          message: error instanceof Error ? error.message : "The download failed.",
        });
      }
      return;
    }
    if (controller.signal.aborted) {
      return;
    }
    modelChanged.current = true;
    setModel("ready");
    returnFocus.current = "chosen";
    setPanel(CLOSED);
    apply("voiceIsolation");
  };

  const cancel = () => {
    download.current?.abort();
    returnFocus.current = "selected";
    setPanel(CLOSED);
  };

  const remove = async () => {
    try {
      await deleteHushModel();
    } catch {
      // The status read swallows errors, so it cannot confirm the model is gone.
      setRemoveFailed(true);
      return;
    }
    setRemoveFailed(false);
    modelChanged.current = true;
    focusAfterRemove.current = true;
    setModel("missing");
    // The person may have chosen another level while the removal ran.
    if (levelRef.current === "voiceIsolation") {
      apply(available === false ? "standard" : "enhanced");
    }
  };

  // What the open microphone really runs, when that is not the chosen level.
  const processing = voice.micProcessing;
  const notRunning =
    processing === null || processing.active === level
      ? null
      : processing.stale
        ? `Your microphone could not switch, so it still uses ${LEVEL_NAMES[processing.active]}.`
        : processing.fallback === "failed" && level === "voiceIsolation"
          ? `Voice isolation is not running right now, so your microphone uses ${LEVEL_NAMES[processing.active]}.`
          : null;

  const percent = panel.kind === "downloading" ? Math.round(panel.progress * 100) : 0;

  return (
    <div ref={root} className="flex flex-col gap-1.5">
      <span className="text-[12px] font-medium text-text-muted">Noise suppression</span>
      {/* Briefly inert while the stored model is being checked (see `select`). */}
      <div ref={segments} inert={model === null} aria-busy={model === null}>
        <SegmentedControl
          label="Noise suppression"
          value={level}
          options={[
            { value: "off", label: "Off" },
            { value: "standard", label: "Standard" },
            { value: "enhanced", label: "Enhanced" },
            { value: "voiceIsolation", label: "Voice isolation" },
          ]}
          onChange={select}
          // On a phone the four segments are about 83 px, narrower than
          // "Voice isolation" on one line, so labels may wrap to two centred
          // lines. The segment keeps its 26 px minimum height.
          className="w-full [&_label]:h-auto [&_label]:min-h-[26px] [&_label]:whitespace-normal [&_label]:px-1.5 [&_label]:py-0.5 [&_label]:text-center [&_label]:leading-tight"
        />
      </div>
      <Text tone="muted" size="xs">
        {describe(level)}
      </Text>
      {notRunning !== null && (
        <Text tone="muted" size="xs">
          {notRunning}
        </Text>
      )}
      {level === "enhanced" && available === false && (
        <Text tone="muted" size="xs">
          Enhanced suppression is not available on this device, so Standard is used instead.
        </Text>
      )}
      {!supported && (level === "voiceIsolation" || blocked) && (
        <Text tone="muted" size="xs">
          Voice isolation is not available on this device, so{" "}
          {level === "voiceIsolation"
            ? available === false
              ? "Standard"
              : "Enhanced"
            : "your current level"}{" "}
          is used instead.
        </Text>
      )}
      {level === "voiceIsolation" &&
        supported &&
        model === "missing" &&
        panel.kind === "closed" && (
          <div className="flex flex-wrap items-center gap-2">
            <Text tone="muted" size="xs">
              The Voice isolation model is not on this device, so{" "}
              {processing !== null
                ? LEVEL_NAMES[processing.active]
                : available === false
                  ? "Standard"
                  : "Enhanced"}{" "}
              is used instead.
            </Text>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                setPanel({ kind: "consent" });
              }}
            >
              Download model
            </Button>
          </div>
        )}
      {panel.kind !== "closed" && (
        <fieldset
          ref={consentPanel}
          tabIndex={-1}
          aria-labelledby={consentHeading}
          className="m-0 flex min-w-0 flex-col gap-2 rounded-input border border-border bg-surface-2 p-3 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
        >
          <Text size="sm" id={consentHeading}>
            Download the Voice isolation model?
          </Text>
          <Text tone="muted" size="xs">
            Removes background noise and other voices near you. Runs on this device. This downloads
            the Hush model ({HUSH_MODEL_SIZE_LABEL}) from Hugging Face once and keeps it on this
            device. Your audio is never sent to Hugging Face.
          </Text>
          {panel.kind === "downloading" && (
            <>
              <ProgressBar value={panel.progress} />
              <Text tone="muted" size="xs" aria-hidden="true">
                Downloading… {percent}%
              </Text>
              <span role="status" aria-live="polite" className="sr-only">
                Downloading, {Math.floor(percent / 25) * 25} percent
              </span>
            </>
          )}
          {panel.kind === "error" && (
            <Text tone="danger" size="xs" role="alert">
              {panel.message}
            </Text>
          )}
          <div className="flex gap-2">
            {panel.kind !== "downloading" && (
              <Button size="sm" variant="primary" onClick={() => void startDownload()}>
                {panel.kind === "error" ? "Try again" : "Download"}
              </Button>
            )}
            <Button size="sm" variant="ghost" onClick={cancel}>
              Cancel
            </Button>
          </div>
        </fieldset>
      )}
      {removeFailed && (
        <Text tone="danger" size="xs" role="alert">
          Could not remove the model. Try again.
        </Text>
      )}
      {model === "ready" && panel.kind === "closed" && (
        <div ref={removeRow}>
          <Button size="sm" variant="ghost" onClick={() => void remove()}>
            Remove downloaded model
          </Button>
        </div>
      )}
    </div>
  );
}
