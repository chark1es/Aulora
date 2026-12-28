import { describe, expect, it } from "vitest";
import {
  backupProblemText,
  backupRequestState,
  backupStatusLabel,
  backupStatusTone,
  composeByteSize,
  formatQuota,
  formatTimestamp,
  licenseStateLabel,
  licenseStateTone,
  nightlyOffText,
  splitByteSize,
} from "../lib/instance-admin";

describe("formatQuota", () => {
  it("calls zero unlimited and passes through sizes", () => {
    expect(formatQuota(0)).toBe("Unlimited");
    expect(formatQuota(1024)).toBe("1.0 KiB");
  });
});

describe("splitByteSize", () => {
  it("renders zero as unlimited in GiB", () => {
    expect(splitByteSize(0)).toEqual({ value: "0", unit: "GiB" });
    expect(splitByteSize(-5)).toEqual({ value: "0", unit: "GiB" });
  });

  it("picks the largest exact unit", () => {
    expect(splitByteSize(1024)).toEqual({ value: "1", unit: "KiB" });
    expect(splitByteSize(1536)).toEqual({ value: "1.5", unit: "KiB" });
    expect(splitByteSize(25 * 1024 * 1024)).toEqual({ value: "25", unit: "MiB" });
    expect(splitByteSize(2 * 1024 ** 3)).toEqual({ value: "2", unit: "GiB" });
    expect(splitByteSize(1024 ** 4)).toEqual({ value: "1", unit: "TiB" });
    expect(splitByteSize(2 * 1024 ** 4)).toEqual({ value: "2", unit: "TiB" });
  });

  it("falls back to KiB below one unit", () => {
    expect(splitByteSize(500)).toEqual({ value: "0.48828125", unit: "KiB" });
  });
});

describe("composeByteSize", () => {
  it("composes integer bytes from a number and unit", () => {
    expect(composeByteSize("0", "GiB")).toBe(0);
    expect(composeByteSize("1", "KiB")).toBe(1024);
    expect(composeByteSize("25", "MiB")).toBe(25 * 1024 * 1024);
    expect(composeByteSize("2.5", "GiB")).toBe(2.5 * 1024 ** 3);
    expect(composeByteSize("1", "TiB")).toBe(1024 ** 4);
  });

  it("rejects empty, negative and non-numeric input", () => {
    expect(composeByteSize("", "MiB")).toBeNull();
    expect(composeByteSize("   ", "MiB")).toBeNull();
    expect(composeByteSize("abc", "MiB")).toBeNull();
    expect(composeByteSize("-1", "KiB")).toBeNull();
    expect(composeByteSize("1,000", "KiB")).toBeNull();
  });

  it("round-trips through splitByteSize", () => {
    for (const bytes of [0, 1024, 1536, 500 * 1024, 25 * 1024 * 1024, 2 * 1024 ** 3, 1024 ** 4]) {
      const { value, unit } = splitByteSize(bytes);
      expect(composeByteSize(value, unit)).toBe(bytes);
    }
  });
});

describe("labels and tones", () => {
  it("labels license states", () => {
    expect(licenseStateLabel("unlicensed")).toBe("Unlicensed");
    expect(licenseStateLabel("active")).toBe("Active");
    expect(licenseStateTone("active")).toBe("secondary");
    expect(licenseStateTone("invalid")).toBe("danger");
    expect(licenseStateTone("unlicensed")).toBe("accent");
  });

  it("labels backup statuses", () => {
    expect(backupStatusLabel("succeeded")).toBe("Succeeded");
    expect(backupStatusLabel("requested")).toBe("Waiting");
    expect(backupStatusTone("failed")).toBe("danger");
    expect(backupStatusTone("running")).toBe("accent");
  });
});

describe("backupProblemText", () => {
  const since = Date.UTC(2026, 10, 2, 3);

  it("says from when backups are missing and where to look", () => {
    const text = backupProblemText({ kind: "missed", since });
    expect(text).toContain("since the night of 2026-11-02 03:00 UTC");
    expect(text).toContain("docker compose logs backup");
  });

  it("gives the runner's reason for a failure", () => {
    expect(backupProblemText({ kind: "failed", since, message: "pg_dump failed" })).toBe(
      "The backup of 2026-11-02 03:00 UTC failed: pg_dump failed",
    );
    expect(backupProblemText({ kind: "failed", since, message: null })).toContain(
      "docker compose logs backup",
    );
  });
});

describe("nightlyOffText", () => {
  const since = Date.UTC(2026, 2, 1, 3);
  const lastSuccessAt = Date.UTC(2026, 10, 2, 3, 5);

  it("says since when they are off and how old the last backup is", () => {
    expect(nightlyOffText({ since, confirmed: true, lastSuccessAt })).toBe(
      "Nightly backups have been off since 2026-03-01 03:00 UTC. The last successful backup is from 2026-11-02 03:05 UTC.",
    );
  });

  it("warns owners whose runner went on making backups", () => {
    const text = nightlyOffText({ since, confirmed: false, lastSuccessAt: null });
    expect(text).toContain("after the night of 2026-03-01 03:00 UTC");
    expect(text).toContain("the backup runner ignored that");
    expect(text).toContain("No successful backup is recorded.");
    expect(nightlyOffText({ since: null, confirmed: false, lastSuccessAt })).toContain(
      "turned off some time ago",
    );
  });
});

describe("backupRequestState", () => {
  const now = Date.UTC(2026, 10, 2, 12);
  const MINUTE = 60_000;
  const alive = { runner: { seenAt: now - 5 * MINUTE }, request: null, frozen: false };

  it("allows a request when a runner reported lately", () => {
    expect(backupRequestState(alive, now)).toEqual({ allowed: true, note: null });
    expect(backupRequestState(undefined, now)).toEqual({ allowed: false, note: null });
  });

  it("leaves the button alone on a server that doesn't report its runner", () => {
    expect(backupRequestState({}, now)).toEqual({ allowed: true, note: null });
  });

  it.each([
    ["is missing or too old", { ...alive, runner: { seenAt: null } }, "No backup runner"],
    [
      "went silent",
      { ...alive, runner: { seenAt: now - 16 * MINUTE } },
      "not reported since 2026-11-02 11:44 UTC",
    ],
    ["can't write because of the freeze", { ...alive, frozen: true }, "frozen for the move"],
  ])("refuses and says why when the runner %s", (_case, status, note) => {
    const state = backupRequestState(status, now);
    expect(state.allowed).toBe(false);
    expect(state.note).toContain(note);
  });

  it("offers no second request while one is open, except a forgotten old one", () => {
    const open = (status: "requested" | "running", startedAt: number) =>
      backupRequestState({ ...alive, request: { status, startedAt } }, now);
    expect(open("requested", now)).toMatchObject({ allowed: false });
    expect(open("requested", now).note).toContain("Waiting");
    expect(open("running", now).note).toContain("running");
    expect(open("requested", now - 25 * 60 * MINUTE).allowed).toBe(true);
  });
});

describe("formatTimestamp", () => {
  it("renders a deterministic UTC string", () => {
    expect(formatTimestamp(Date.UTC(2026, 8, 26, 3, 5))).toBe("2026-09-26 03:05 UTC");
  });
});
