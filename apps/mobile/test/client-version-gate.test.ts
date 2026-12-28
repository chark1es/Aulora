import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

/** What a person on a phone can do once their server asks for a newer app. */

const openURL = vi.hoisted(() => vi.fn());
vi.mock("react-native", () => ({
  Linking: { openURL },
  Platform: { OS: "android" },
  View: "View",
}));
vi.mock("expo-application", () => ({ nativeApplicationVersion: "1.9.2" }));
vi.mock("@aulora/ui-native", () => ({ Button: "Button", Heading: "Heading", Text: "Text" }));
vi.mock("../src/components/layout/ScreenContainer", () => ({ ScreenContainer: "ScreenContainer" }));
vi.mock("../src/components/RecoveryButton", () => ({ RecoveryButton: "RecoveryButton" }));

import { ClientVersionRequired } from "../src/components/ClientVersionGate";

type Element = ReactElement<{ children?: ReactNode; onPress?: () => void }>;

/** The labels of the screen's buttons, with what each does. */
function buttons(
  minimum: string,
  serverVersion: string,
  onSwitchServer = vi.fn(),
  needs: string | null = null,
) {
  const found = new Map<string, () => void>();
  const visit = (node: ReactNode): void => {
    if (Array.isArray(node)) {
      node.forEach(visit);
      return;
    }
    if (typeof node !== "object" || node === null) return;
    const { type, props } = node as Element;
    if (type === "Button" && props.onPress) found.set(String(props.children), props.onPress);
    else visit(props.children);
  };
  const policy = { minClientVersion: minimum };
  const address = "https://chat.example.com";
  visit(ClientVersionRequired({ policy, serverVersion, address, needs, onSwitchServer }));
  return found;
}

beforeEach(() => {
  openURL.mockClear();
});

describe("mobile update screen", () => {
  it("opens the store for an update within 1.x", () => {
    const found = buttons("1.10.0", "1.10.0");
    expect([...found.keys()]).toEqual(["Open store", "Use a different server"]);
    found.get("Open store")?.();
    expect(openURL).toHaveBeenCalledWith(expect.stringContaining("play.google.com"));
  });

  it("opens the page of the 2.x apps once the server has moved, never the store", () => {
    const found = buttons("2.0.0", "2.0.0");
    expect([...found.keys()]).toEqual(["Get Aulora 2", "Use a different server"]);
    found.get("Get Aulora 2")?.();
    expect(openURL).toHaveBeenCalledWith(
      "https://github.com/chark1es/Aulora/releases/tag/apps-stable",
    );
  });

  it("leads a phone that is too old for 2.x to the browser", () => {
    const found = buttons("2.0.0", "2.0.0", vi.fn(), "iOS 18");
    expect([...found.keys()]).toEqual(["Open in browser", "Use a different server"]);
    found.get("Open in browser")?.();
    expect(openURL).toHaveBeenCalledWith("https://chat.example.com");
  });

  it("says nothing about the phone’s age while the server still moves", () => {
    const found = buttons("2.0.0", "1.9.2", vi.fn(), "iOS 18");
    expect([...found.keys()]).toEqual(["Use a different server"]);
  });

  it("offers nothing to install while the server still moves", () => {
    const onSwitchServer = vi.fn();
    const found = buttons("2.0.0", "1.9.2", onSwitchServer);
    expect([...found.keys()]).toEqual(["Use a different server"]);
    found.get("Use a different server")?.();
    expect(onSwitchServer).toHaveBeenCalledOnce();
  });
});
