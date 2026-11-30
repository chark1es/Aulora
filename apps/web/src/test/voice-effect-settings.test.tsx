import { DEFAULT_VOICE_SETTINGS, type VoiceDeviceSettings } from "@aulora/core";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BackgroundSettings } from "../components/voice/BackgroundSettings";
import { NoiseSuppressionSetting } from "../components/voice/NoiseSuppressionSetting";
import { StreamSettings } from "../components/voice/StreamSettings";

const state = vi.hoisted(() => ({
  settings: {} as VoiceDeviceSettings,
  updateSettings: vi.fn(),
  enhancedAvailable: true,
  effectsSupported: true,
  isolationSupported: true,
  modelStatus: "missing" as "missing" | "ready" | "unavailable",
  statusFails: false,
  pendingStatus: null as Promise<"missing" | "ready" | "unavailable"> | null,
  download: vi.fn(),
  deleteModel: vi.fn(),
  micProcessing: null as {
    active: "off" | "standard" | "enhanced" | "voiceIsolation";
    fallback: "model-missing" | "failed" | "unavailable" | null;
    stale: boolean;
  } | null,
  modelListeners: new Set<() => void>(),
}));

vi.mock("../providers/VoiceProvider", () => ({
  useVoice: () => ({
    settings: state.settings,
    updateSettings: state.updateSettings,
    micProcessing: state.micProcessing,
  }),
}));
vi.mock("../lib/voice/mic-pipeline", () => ({
  enhancedNoiseSuppressionAvailable: () => Promise.resolve(state.enhancedAvailable),
  voiceIsolationSupported: () => state.isolationSupported,
}));
vi.mock("../lib/voice/hush-model", () => ({
  hushModelRevision: () => 0,
  HUSH_MODEL_SIZE_LABEL: "8.6 MB",
  hushModelStatus: () =>
    state.statusFails
      ? Promise.reject(new Error("unreadable"))
      : (state.pendingStatus ?? Promise.resolve(state.modelStatus)),
  downloadHushModel: (onProgress: (fraction: number) => void, signal: AbortSignal) =>
    state.download(onProgress, signal),
  deleteHushModel: () => state.deleteModel(),
  subscribeHushModel: (listener: () => void) => {
    state.modelListeners.add(listener);
    return () => state.modelListeners.delete(listener);
  },
}));
vi.mock("../lib/voice/effects/background-effect", () => ({
  backgroundEffectsSupported: () => state.effectsSupported,
}));

/** Renders the setting and lets the stored-model check finish. */
async function renderReady() {
  render(<NoiseSuppressionSetting />);
  await act(async () => {});
}

function use(overrides: Partial<VoiceDeviceSettings> = {}) {
  state.settings = { ...DEFAULT_VOICE_SETTINGS, ...overrides };
}

beforeEach(() => {
  state.updateSettings.mockReset();
  state.enhancedAvailable = true;
  state.effectsSupported = true;
  state.isolationSupported = true;
  state.modelStatus = "missing";
  state.download.mockReset();
  state.pendingStatus = null;
  state.statusFails = false;
  state.deleteModel.mockReset();
  state.deleteModel.mockResolvedValue(undefined);
  state.micProcessing = null;
  state.modelListeners.clear();
  use();
});

describe("NoiseSuppressionSetting", () => {
  it("shows Standard for the default and maps each level to the two flags", async () => {
    const user = userEvent.setup();
    render(<NoiseSuppressionSetting />);
    expect(screen.getByRole("radio", { name: "Standard" })).toBeChecked();

    await user.click(screen.getByRole("radio", { name: "Enhanced" }));
    expect(state.updateSettings).toHaveBeenLastCalledWith({
      noiseSuppression: true,
      enhancedNoiseSuppression: true,
      voiceIsolation: false,
    });
    await user.click(screen.getByRole("radio", { name: "Off" }));
    expect(state.updateSettings).toHaveBeenLastCalledWith({
      noiseSuppression: false,
      enhancedNoiseSuppression: false,
      voiceIsolation: false,
    });
  });

  it("reflects the stored level", () => {
    use({ noiseSuppression: true, enhancedNoiseSuppression: true });
    render(<NoiseSuppressionSetting />);
    expect(screen.getByRole("radio", { name: "Enhanced" })).toBeChecked();
  });

  it("says so when the AI denoiser cannot run, instead of silently doing less", async () => {
    use({ noiseSuppression: true, enhancedNoiseSuppression: true });
    state.enhancedAvailable = false;
    render(<NoiseSuppressionSetting />);
    await waitFor(() => {
      expect(screen.getByText(/not available on this device/i)).toBeInTheDocument();
    });
  });

  it("stays quiet about availability when Enhanced is not selected", async () => {
    state.enhancedAvailable = false;
    render(<NoiseSuppressionSetting />);
    await Promise.resolve();
    expect(screen.queryByText(/not available on this device/i)).toBeNull();
  });
});

describe("NoiseSuppressionSetting voice isolation", () => {
  const ISOLATION = {
    noiseSuppression: true,
    enhancedNoiseSuppression: false,
    voiceIsolation: true,
  };

  it("asks before downloading and does not change the level yet", async () => {
    const user = userEvent.setup();
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(screen.getByText(/Removes background noise and other voices near you/)).toBeVisible();
    expect(screen.getByText(/8\.6 MB/)).toBeVisible();
    expect(screen.getByText(/Hugging Face/)).toBeVisible();
    expect(state.download).not.toHaveBeenCalled();
    expect(state.updateSettings).not.toHaveBeenCalled();
    expect(screen.getByRole("radio", { name: "Standard" })).toBeChecked();
  });

  it("does not show the download consent while the stored model is still being checked", async () => {
    const user = userEvent.setup();
    let resolve: (status: "missing") => void = () => undefined;
    state.pendingStatus = new Promise((done) => {
      resolve = done;
    });
    render(<NoiseSuppressionSetting />);
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(screen.queryByRole("button", { name: "Download" })).toBeNull();
    expect(state.updateSettings).not.toHaveBeenCalled();
    await act(async () => {
      resolve("missing");
    });
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(screen.getByRole("button", { name: "Download" })).toBeVisible();
  });

  it("moves focus to the consent panel when it opens", async () => {
    const user = userEvent.setup();
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(
      screen.getByRole("group", { name: "Download the Voice isolation model?" }),
    ).toHaveFocus();
  });

  it("lets the labels wrap so all four options fit a phone width", async () => {
    await renderReady();
    const segments = screen.getByRole("group", { name: "Noise suppression" });
    expect(segments.className).toContain("[&_label]:whitespace-normal");
    expect(segments.className).toContain("[&_label]:min-h-[26px]");
  });

  it("shows progress, then applies voice isolation once the download succeeds", async () => {
    const user = userEvent.setup();
    let finish: () => void = () => undefined;
    state.download.mockImplementation(
      (onProgress: (fraction: number) => void) =>
        new Promise<void>((resolve) => {
          onProgress(0.42);
          finish = resolve;
        }),
    );
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    expect(await screen.findByRole("progressbar")).toHaveAttribute("aria-valuenow", "42");
    expect(state.updateSettings).not.toHaveBeenCalled();
    finish();
    await waitFor(() => {
      expect(state.updateSettings).toHaveBeenCalledWith(ISOLATION);
    });
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByRole("button", { name: "Remove downloaded model" })).toBeVisible();
  });

  it("keeps the old level when the user cancels, including mid-download", async () => {
    const user = userEvent.setup();
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("button", { name: "Download" })).toBeNull();

    let signal: AbortSignal | undefined;
    state.download.mockImplementation(
      (_progress: unknown, abort: AbortSignal) =>
        new Promise<void>((_resolve, reject) => {
          signal = abort;
          abort.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
        }),
    );
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(signal?.aborted).toBe(true);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(state.updateSettings).not.toHaveBeenCalled();
  });

  it("shows a failure and lets the user retry", async () => {
    const user = userEvent.setup();
    state.download.mockRejectedValueOnce(new Error("Could not reach Hugging Face."));
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not reach Hugging Face.");
    expect(state.updateSettings).not.toHaveBeenCalled();

    state.download.mockResolvedValueOnce(undefined);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => {
      expect(state.updateSettings).toHaveBeenCalledWith(ISOLATION);
    });
  });

  it("switches straight over when the model is already downloaded", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    await renderReady();
    await screen.findByRole("button", { name: "Remove downloaded model" });
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(state.download).not.toHaveBeenCalled();
    expect(state.updateSettings).toHaveBeenCalledWith(ISOLATION);
  });

  it("removes the model and falls back to Enhanced when voice isolation was active", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    use(ISOLATION);
    await renderReady();
    expect(screen.getByRole("radio", { name: "Voice isolation" })).toBeChecked();
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    await waitFor(() => {
      expect(state.updateSettings).toHaveBeenCalledWith({
        noiseSuppression: true,
        enhancedNoiseSuppression: true,
        voiceIsolation: false,
      });
    });
    expect(state.deleteModel).toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Remove downloaded model" })).toBeNull();
  });

  it("says so when the model could not be removed, and keeps the level", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    use(ISOLATION);
    state.deleteModel.mockRejectedValue(new Error("blocked"));
    await renderReady();
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not remove the model");
    expect(state.updateSettings).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Remove downloaded model" })).toBeVisible();

    // The next successful removal clears the message.
    state.deleteModel.mockResolvedValue(undefined);
    await user.click(screen.getByRole("button", { name: "Remove downloaded model" }));
    await waitFor(() => {
      expect(screen.queryByRole("alert")).toBeNull();
    });
  });

  it("does not re-check the status after a failed removal", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    use(ISOLATION);
    state.deleteModel.mockRejectedValue(new Error("blocked"));
    await renderReady();
    const remove = await screen.findByRole("button", { name: "Remove downloaded model" });
    // A status read that swallowed the failure would report "missing".
    state.modelStatus = "missing";
    await user.click(remove);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not remove the model");
    expect(screen.getByRole("button", { name: "Remove downloaded model" })).toBeVisible();
    expect(screen.getByRole("radio", { name: "Voice isolation" })).toBeChecked();
    expect(state.updateSettings).not.toHaveBeenCalled();
  });

  it("keeps a newer choice when a slow removal finishes", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    use(ISOLATION);
    let finish: () => void = () => undefined;
    state.deleteModel.mockReturnValue(
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
    );
    const view = render(<NoiseSuppressionSetting />);
    await act(async () => {});
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    await user.click(screen.getByRole("radio", { name: "Off" }));
    expect(state.updateSettings).toHaveBeenCalledTimes(1);
    use({ noiseSuppression: false, enhancedNoiseSuppression: false, voiceIsolation: false });
    view.rerender(<NoiseSuppressionSetting />);
    await act(async () => {
      finish();
    });
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Remove downloaded model" })).toBeNull();
    });
    expect(state.updateSettings).toHaveBeenCalledTimes(1);
  });

  it("opens the control after five seconds if the status read hangs", async () => {
    vi.useFakeTimers();
    try {
      state.pendingStatus = new Promise(() => undefined);
      render(<NoiseSuppressionSetting />);
      const wrapper = screen
        .getByRole("group", { name: "Noise suppression" })
        .closest("[aria-busy]");
      expect(wrapper).toHaveAttribute("aria-busy", "true");
      await act(async () => {
        vi.advanceTimersByTime(5000);
      });
      expect(wrapper).toHaveAttribute("aria-busy", "false");
    } finally {
      vi.useRealTimers();
    }
  });

  it("uses a slow status read once it arrives after the timeout", async () => {
    vi.useFakeTimers();
    try {
      let finish: (status: "ready") => void = () => undefined;
      state.pendingStatus = new Promise((resolve) => {
        finish = resolve;
      });
      render(<NoiseSuppressionSetting />);
      await act(async () => {
        vi.advanceTimersByTime(5000);
      });
      expect(screen.queryByRole("button", { name: "Remove downloaded model" })).toBeNull();
      await act(async () => {
        finish("ready");
      });
      expect(screen.getByRole("button", { name: "Remove downloaded model" })).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps focus on the consent panel when the download starts", async () => {
    const user = userEvent.setup();
    state.download.mockReturnValue(new Promise<void>(() => undefined));
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    expect(
      await screen.findByRole("group", { name: "Download the Voice isolation model?" }),
    ).toHaveFocus();
  });

  it("does not steal focus when the download finishes after the user moved on", async () => {
    const user = userEvent.setup();
    let finish: () => void = () => undefined;
    state.download.mockReturnValue(
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
    );
    render(
      <>
        <button type="button">Elsewhere</button>
        <NoiseSuppressionSetting />
      </>,
    );
    await act(async () => {});
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    await act(async () => {
      finish();
    });
    expect(state.updateSettings).toHaveBeenCalledWith(ISOLATION);
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
  });

  it("does not move focus on Cancel when it is already elsewhere", async () => {
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Elsewhere</button>
        <NoiseSuppressionSetting />
      </>,
    );
    await act(async () => {});
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    const cancel = screen.getByRole("button", { name: "Cancel" });
    await act(async () => {
      cancel.click();
      screen.getByRole("button", { name: "Elsewhere" }).focus();
    });
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
  });

  it("moves focus to the selected level after a successful removal", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    await renderReady();
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    await waitFor(() => {
      expect(screen.getByRole("radio", { name: "Standard" })).toHaveFocus();
    });
  });

  it("does not abort a download when Voice isolation is selected again", async () => {
    const user = userEvent.setup();
    let signal: AbortSignal | undefined;
    state.download.mockImplementation((_progress: unknown, abort: AbortSignal) => {
      signal = abort;
      return new Promise<void>(() => undefined);
    });
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(signal?.aborted).toBe(false);
    expect(screen.getByRole("progressbar")).toBeVisible();
  });

  it("returns focus to the chosen level once the download finishes", async () => {
    const user = userEvent.setup();
    state.download.mockResolvedValue(undefined);
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() => {
      expect(screen.getByRole("radio", { name: "Voice isolation" })).toHaveFocus();
    });
  });

  it("returns focus to the selected level when the user cancels", async () => {
    const user = userEvent.setup();
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("radio", { name: "Standard" })).toHaveFocus();
  });

  it("leaves the level alone when removing the model while another level is active", async () => {
    const user = userEvent.setup();
    state.modelStatus = "ready";
    await renderReady();
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    await waitFor(() => {
      expect(state.deleteModel).toHaveBeenCalled();
    });
    expect(state.updateSettings).not.toHaveBeenCalled();
  });

  it("says so when voice isolation cannot run here", async () => {
    const user = userEvent.setup();
    state.isolationSupported = false;
    state.modelStatus = "unavailable";
    await renderReady();
    await user.click(screen.getByRole("radio", { name: "Voice isolation" }));
    expect(screen.getByText(/Voice isolation is not available on this device/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Download" })).toBeNull();
    expect(state.updateSettings).not.toHaveBeenCalled();
  });

  it("offers a re-download when voice isolation is selected but the model is gone", async () => {
    use(ISOLATION);
    await renderReady();
    expect(await screen.findByText(/model is not on this device/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Download model" })).toBeVisible();
  });
});

describe("NoiseSuppressionSetting when the model changes behind its back", () => {
  const ISOLATION = {
    noiseSuppression: true,
    enhancedNoiseSuppression: false,
    voiceIsolation: true,
  };
  const notify = async () => {
    await act(async () => {
      for (const listener of [...state.modelListeners]) {
        listener();
      }
    });
  };

  it("shows the model as missing once it is reported missing, even after a removal here", async () => {
    use(ISOLATION);
    state.modelStatus = "ready";
    await renderReady();
    expect(await screen.findByRole("button", { name: "Remove downloaded model" })).toBeVisible();
    expect(screen.queryByText(/model is not on this device/)).toBeNull();

    state.modelStatus = "missing";
    await notify();
    expect(
      screen.getByText(/model is not on this device, so Enhanced is used instead/),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Download model" })).toBeVisible();
  });

  it("applies a notification read after this control changed the model itself", async () => {
    const user = userEvent.setup();
    use(ISOLATION);
    state.modelStatus = "ready";
    await renderReady();
    await user.click(await screen.findByRole("button", { name: "Remove downloaded model" }));
    expect(await screen.findByRole("button", { name: "Download model" })).toBeVisible();

    // The model is back (downloaded elsewhere), then gone again.
    state.modelStatus = "ready";
    await notify();
    expect(screen.getByRole("button", { name: "Remove downloaded model" })).toBeVisible();
    state.modelStatus = "missing";
    await notify();
    expect(screen.getByRole("button", { name: "Download model" })).toBeVisible();
  });

  it("counts an unreadable store as missing and stops listening on unmount", async () => {
    use(ISOLATION);
    state.modelStatus = "ready";
    const { unmount } = render(<NoiseSuppressionSetting />);
    await act(async () => {});
    state.statusFails = true;
    await notify();
    expect(screen.getByRole("button", { name: "Download model" })).toBeVisible();
    unmount();
    expect(state.modelListeners.size).toBe(0);
  });
});

describe("NoiseSuppressionSetting showing what the microphone runs", () => {
  const ISOLATION = {
    noiseSuppression: true,
    enhancedNoiseSuppression: false,
    voiceIsolation: true,
  };
  const running = (
    active: "off" | "standard" | "enhanced" | "voiceIsolation",
    fallback: "model-missing" | "failed" | "unavailable" | null,
    stale = false,
  ) => {
    state.micProcessing = { active, fallback, stale };
  };

  it("says the microphone could not switch when the reopen failed", async () => {
    use(ISOLATION);
    state.modelStatus = "ready";
    running("standard", null, true);
    await renderReady();
    expect(
      screen.getByText("Your microphone could not switch, so it still uses Standard."),
    ).toBeVisible();
  });

  it("says Voice isolation is not running after a failure", async () => {
    use(ISOLATION);
    state.modelStatus = "ready";
    running("enhanced", "failed");
    await renderReady();
    expect(
      screen.getByText(
        "Voice isolation is not running right now, so your microphone uses Enhanced.",
      ),
    ).toBeVisible();
  });

  it("adds nothing for a missing model or an unavailable denoiser", async () => {
    use(ISOLATION);
    running("enhanced", "model-missing");
    await renderReady();
    expect(screen.queryByText(/is not running right now|could not switch/)).toBeNull();
    // The existing download row covers it.
    expect(screen.getByText(/model is not on this device/)).toBeVisible();
    cleanup();

    running("standard", "unavailable");
    await renderReady();
    expect(screen.queryByText(/is not running right now|could not switch/)).toBeNull();
  });

  it("names the level the microphone runs in the missing-model text", async () => {
    use(ISOLATION);
    running("standard", "model-missing");
    await renderReady();
    expect(
      screen.getByText(/model is not on this device, so Standard is used instead/),
    ).toBeVisible();
  });

  it("stays quiet when the microphone runs the chosen level or there is none", async () => {
    use(ISOLATION);
    state.modelStatus = "ready";
    running("voiceIsolation", null);
    await renderReady();
    expect(screen.queryByText(/is not running right now|could not switch/)).toBeNull();
    cleanup();

    state.micProcessing = null;
    await renderReady();
    expect(screen.queryByText(/is not running right now|could not switch/)).toBeNull();
  });

  it("does not blame Voice isolation for a failure when another level is chosen", async () => {
    use({ noiseSuppression: true, enhancedNoiseSuppression: true, voiceIsolation: false });
    running("standard", "failed");
    await renderReady();
    expect(screen.queryByText(/is not running right now/)).toBeNull();
  });
});

describe("BackgroundSettings", () => {
  it("offers no blur or backdrop controls while the effect is off", () => {
    render(<BackgroundSettings />);
    expect(screen.queryByRole("radio", { name: "Strong blur" })).toBeNull();
  });

  it("offers blur strength once blur is on, but no backdrops", () => {
    use({ backgroundEffect: "blur" });
    render(<BackgroundSettings />);
    expect(screen.getByRole("radio", { name: "Strong blur" })).toBeChecked();
    expect(screen.queryByRole("radiogroup", { name: "Background image" })).toBeNull();
  });

  it("offers the built-in backdrops for the image effect and selects one", async () => {
    use({ backgroundEffect: "image", backgroundImage: "dusk" });
    const user = userEvent.setup();
    render(<BackgroundSettings />);
    expect(screen.getByRole("radio", { name: "Dusk" })).toBeChecked();
    await user.click(screen.getByRole("radio", { name: "Aurora" }));
    expect(state.updateSettings).toHaveBeenCalledWith({ backgroundImage: "aurora" });
  });

  it("explains why effects are unavailable instead of offering dead controls", () => {
    state.effectsSupported = false;
    use({ backgroundEffect: "blur" });
    render(<BackgroundSettings />);
    expect(screen.getByText(/need WebGL 2/i)).toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: "Strong blur" })).toBeNull();
  });
});

describe("StreamSettings", () => {
  it("defaults to 1080p at 60 fps and updates resolution and frame rate independently", async () => {
    const user = userEvent.setup();
    render(<StreamSettings />);
    expect(screen.getByRole("radio", { name: "1080p" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "60 fps" })).toBeChecked();
    expect(screen.getByText(/60 fps suits video, games and scrolling/)).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "4K" }));
    expect(state.updateSettings).toHaveBeenLastCalledWith({ streamResolution: "2160p" });
    await user.click(screen.getByRole("radio", { name: "15 fps" }));
    expect(state.updateSettings).toHaveBeenLastCalledWith({ streamFrameRate: 15 });
  });

  it("describes the chosen combination", () => {
    use({ streamResolution: "1440p", streamFrameRate: 15 });
    render(<StreamSettings />);
    expect(screen.getByText(/15 fps keeps text sharpest/)).toBeInTheDocument();
    expect(screen.getByText(/1440p and 4K need a fast upload/)).toBeInTheDocument();
    expect(screen.getByText(/Applies the next time you start sharing/)).toBeInTheDocument();
  });

  it("toggles whether the shared screen's sound goes along", async () => {
    const user = userEvent.setup();
    render(<StreamSettings />);
    await user.click(screen.getByRole("switch", { name: /Share sound/ }));
    expect(state.updateSettings).toHaveBeenCalledWith({ streamAudio: false });
  });
});
