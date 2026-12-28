import { describe, expect, it } from "vitest";
import { nextAppNeeds } from "../src/next-app-needs";

describe("nextAppNeeds", () => {
  it("holds back phones that 1.x still supports and 2.x doesn’t", () => {
    for (const version of ["16.4", "17.7.2"]) {
      expect(nextAppNeeds("ios", version)).toBe("iOS 18");
    }
    for (const version of ["7.0", "8.1.0", "9"]) {
      expect(nextAppNeeds("android", version)).toBe("Android 10");
    }
  });

  it("says nothing where the new app runs", () => {
    for (const version of ["18", "18.0", "18.0.1", "26.1"]) {
      expect(nextAppNeeds("ios", version)).toBeNull();
    }
    for (const version of ["10", "10.0", "16"]) {
      expect(nextAppNeeds("android", version)).toBeNull();
    }
  });

  it("takes the limits of the feed, higher or lower", () => {
    const feed = (version: string, name: string) => ({ needs: { ios: { version, name } } });
    expect(nextAppNeeds("ios", "18.4", feed("19.0", "iOS 19"))).toBe("iOS 19");
    expect(nextAppNeeds("ios", "17.0", feed("17.0", "iOS 17"))).toBeNull();
    expect(nextAppNeeds("android", "9", feed("19.0", "iOS 19"))).toBe("Android 10");
  });

  it("keeps the built-in limit when the feed is damaged", () => {
    const damaged: unknown[] = [
      null,
      "17",
      { needs: null },
      { needs: { ios: "17.0" } },
      { needs: { ios: { version: "17.0" } } },
      { needs: { ios: { version: "seventeen", name: "iOS 17" } } },
      { needs: { ios: { version: 17, name: "iOS 17" } } },
      { needs: { ios: { version: "17.0", name: " " } } },
      { needs: { ios: { version: "17.0", name: "x".repeat(61) } } },
    ];
    for (const feed of damaged) {
      expect(nextAppNeeds("ios", "17.0", feed)).toBe("iOS 18");
    }
  });

  it("leaves an unknown version to the phone’s own check", () => {
    expect(nextAppNeeds("ios", "undefined")).toBeNull();
    expect(nextAppNeeds("android", "")).toBeNull();
  });
});
