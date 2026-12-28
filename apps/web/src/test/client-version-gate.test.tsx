import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ClientVersionNotice, ClientVersionRequired } from "../components/ClientVersionGate";
import { CLIENT_VERSION } from "../lib/client-version";
import type { TauriGlobal } from "../lib/desktop";

beforeEach(() => {
  globalThis.localStorage.clear();
});

describe("client version gate", () => {
  it("reports the injected client version", () => {
    expect(CLIENT_VERSION).not.toBe("0.0.0-dev");
  });

  it("shows the required update screen with both versions and an action", () => {
    render(<ClientVersionRequired policy={{ minClientVersion: "9.0.0" }} />);
    expect(screen.getByTestId("client-update-required")).toBeInTheDocument();
    expect(screen.getByText(/needs Aulora v9\.0\.0 or newer/)).toBeInTheDocument();
    expect(
      screen.getByText((text) => text.includes(`running v${CLIENT_VERSION}`)),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reload to update" })).toBeInTheDocument();
  });

  it("shows a recommended update notice and dismisses it for that version", async () => {
    const user = userEvent.setup();
    render(<ClientVersionNotice recommendedVersion="1.99.0" />);
    expect(screen.getByTestId("client-version-notice")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Later" }));
    expect(screen.queryByTestId("client-version-notice")).not.toBeInTheDocument();
    expect(globalThis.localStorage.getItem("aulora:client-version-dismissed")).toBe("1.99.0");
  });

  it("renders no notice when the client meets the recommendation", () => {
    render(<ClientVersionNotice recommendedVersion={CLIENT_VERSION} />);
    expect(screen.queryByTestId("client-version-notice")).not.toBeInTheDocument();
  });

  it("does not recommend an app that could not open this server", () => {
    render(<ClientVersionNotice recommendedVersion="2.0.0" />);
    expect(screen.queryByTestId("client-version-notice")).not.toBeInTheDocument();
  });
});

describe("a server that moves to 2.0", () => {
  const policy = { minClientVersion: "2.0.0" };
  const shell = globalThis as { __TAURI__?: TauriGlobal };
  const saved = shell.__TAURI__;
  afterEach(() => {
    if (saved === undefined) delete shell.__TAURI__;
    else shell.__TAURI__ = saved;
  });

  it("offers no update while the server still runs 1.x", async () => {
    const onSwitchServer = vi.fn();
    render(
      <ClientVersionRequired
        policy={policy}
        serverVersion="1.9.2"
        onSwitchServer={onSwitchServer}
      />,
    );
    expect(screen.getByText("This server is moving")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /update/i })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Export unsent messages" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Use a different server" }));
    expect(onSwitchServer).toHaveBeenCalledOnce();
  });

  it("looks for the 2.0 app once the server has moved, and names the way out", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "check_for_app_update"
        ? { updateAvailable: false, currentVersion: "1.9.2" }
        : undefined,
    );
    shell.__TAURI__ = { core: { invoke } };
    render(
      <ClientVersionRequired policy={policy} serverVersion="2.0.0" onSwitchServer={vi.fn()} />,
    );
    expect(screen.getByText(/works only with servers that have moved/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Get Aulora 2" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use a different server" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Update now" }));
    expect(invoke).toHaveBeenCalledWith("check_for_app_update", { nextMajor: true });
    await userEvent.click(await screen.findByRole("button", { name: "Get Aulora 2" }));
    expect(invoke).toHaveBeenCalledWith("open_external", {
      url: "https://github.com/chark1es/Aulora/releases/tag/apps-stable",
    });
  });

  it("keeps this app on a computer that is too old for 2.0, without anybody asking", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "check_for_app_update"
        ? { updateAvailable: false, currentVersion: "1.9.2", needs: "macOS 12" }
        : undefined,
    );
    shell.__TAURI__ = { core: { invoke } };
    const onSwitchServer = vi.fn();
    render(
      <ClientVersionRequired
        policy={policy}
        serverVersion="2.0.0"
        address="https://chat.example.com"
        onSwitchServer={onSwitchServer}
      />,
    );
    expect(await screen.findByText("This computer is too old for Aulora 2")).toBeInTheDocument();
    expect(screen.getByText(/needs macOS 12 or newer/)).toBeInTheDocument();
    for (const name of ["Update now", "Get Aulora 2"]) {
      expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
    }
    expect(screen.getByRole("button", { name: "Export unsent messages" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Open in browser" }));
    expect(invoke).toHaveBeenCalledWith("open_external", { url: "https://chat.example.com" });
    await userEvent.click(screen.getByRole("button", { name: "Use a different server" }));
    expect(onSwitchServer).toHaveBeenCalledOnce();
    // It looked once, and never touched the installed app.
    const asked = invoke.mock.calls.map(([command]) => command);
    expect(asked.filter((command) => command === "check_for_app_update")).toHaveLength(1);
    expect(asked).not.toContain("download_app_update");
    expect(asked).not.toContain("install_app_update");
  });

  it("downloads and installs the 2.0 app from the same place", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "check_for_app_update"
        ? { updateAvailable: true, currentVersion: "1.9.2", version: "2.0.0" }
        : undefined,
    );
    shell.__TAURI__ = { core: { invoke } };
    render(<ClientVersionRequired policy={policy} serverVersion="2.0.0" />);
    await userEvent.click(screen.getByRole("button", { name: "Update now" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("install_app_update", undefined);
    });
    expect(invoke).toHaveBeenCalledWith("download_app_update", { nextMajor: true });
  });

  it("keeps asking the usual feed for an update within 1.x, and says why it failed", async () => {
    const error = "The update server did not answer.";
    const invoke = vi.fn(async () => ({ updateAvailable: false, currentVersion: "1.9.2", error }));
    shell.__TAURI__ = { core: { invoke } };
    const within = { minClientVersion: "1.99.0" };
    render(<ClientVersionRequired policy={within} serverVersion="1.99.0" />);
    await userEvent.click(screen.getByRole("button", { name: "Update now" }));
    expect(invoke).toHaveBeenCalledWith("check_for_app_update", undefined);
    expect(invoke).not.toHaveBeenCalledWith("check_for_app_update", { nextMajor: true });
    expect(await screen.findByText(error)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Get Aulora 2" })).not.toBeInTheDocument();
  });
});
