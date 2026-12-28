import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  BackupsSection,
  type Overview,
  OverviewSection,
} from "../components/admin/instance/InstanceSections";

const mock = vi.hoisted(() => ({ runs: [] as unknown[] }));

vi.mock("convex/react", () => ({
  useQuery: () => mock.runs,
  useMutation: () => vi.fn(),
}));
vi.mock("../components/admin/instance/UpdatesCard", () => ({ UpdatesCard: () => null }));

const NIGHT = Date.UTC(2026, 10, 2, 3);

function overviewWith(backups: Record<string, unknown>): Overview {
  return {
    version: "0.0.0",
    apiVersion: 1,
    counts: { members: 1, channels: 1, devices: 1, files: 0 },
    storage: { usedBytes: 0, quotaBytes: 0, maxUploadBytes: 1024 },
    license: { state: "unlicensed", note: "" },
    backups: { enabled: true, runnerConfigured: true, lastRun: null, ...backups },
  } as unknown as Overview;
}

describe("backups in the instance panel", () => {
  beforeEach(() => {
    mock.runs = [];
  });

  it("shows an error when nights pass without a result", () => {
    const overview = overviewWith({ problem: { kind: "missed", since: NIGHT } });
    render(<BackupsSection overview={overview} />);
    expect(screen.getByRole("alert")).toHaveTextContent("since the night of 2026-11-02 03:00 UTC");
  });

  it("shows why a backup failed, above the list and in it", () => {
    const message = "cannot write to /backup";
    mock.runs = [
      {
        id: "run-1",
        trigger: "cron",
        status: "failed",
        startedAt: NIGHT,
        finishedAt: NIGHT,
        sizeBytes: null,
        location: null,
        message,
      },
    ];
    const overview = overviewWith({ problem: { kind: "failed", since: NIGHT, message } });
    render(<BackupsSection overview={overview} />);
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(screen.getByTestId("instance-backup-list")).toHaveTextContent(message);
  });

  it("marks the overview, where an owner lands first", () => {
    const overview = overviewWith({ problem: { kind: "missed", since: NIGHT } });
    render(<OverviewSection overview={overview} />);
    expect(screen.getByTestId("instance-overview")).toHaveTextContent("Needs attention");
  });

  // `undefined` is what a server older than the field sends.
  it.each([null, undefined])("stays quiet when the problem is %s", (problem) => {
    const overview = overviewWith({ problem });
    render(<BackupsSection overview={overview} />);
    render(<OverviewSection overview={overview} />);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("instance-overview")).toHaveTextContent("No runs recorded yet.");
  });
});
