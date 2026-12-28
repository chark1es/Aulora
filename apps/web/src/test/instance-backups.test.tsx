import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ConvexError } from "convex/values";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  BackupsSection,
  type Overview,
  OverviewSection,
} from "../components/admin/instance/InstanceSections";

const mock = vi.hoisted(() => ({
  runs: [] as unknown[],
  status: {} as unknown,
  mutate: vi.fn(),
}));

vi.mock("convex/react", async () => {
  const { getFunctionName } = await import("convex/server");
  return {
    useQuery: (reference: Parameters<typeof getFunctionName>[0]) =>
      getFunctionName(reference) === "backups:list" ? mock.runs : mock.status,
    useMutation: () => mock.mutate,
  };
});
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
    mock.status = { runner: { seenAt: Date.now() }, request: null, frozen: false };
    mock.mutate.mockReset().mockResolvedValue(null);
  });

  it("sends a request, and shows the server's reason when it is refused", async () => {
    render(<BackupsSection overview={overviewWith({ problem: null })} />);
    const button = screen.getByRole("button", { name: "Request backup now" });
    await userEvent.click(button);
    expect(mock.mutate).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(button).toBeEnabled());
    expect(screen.queryByRole("alert")).toBeNull();
    mock.mutate.mockRejectedValue(new ConvexError("The backup runner has stopped reporting."));
    await userEvent.click(button);
    expect(await screen.findByRole("alert")).toHaveTextContent("has stopped reporting");
  });

  it("disables the button and says why when no runner would answer", () => {
    mock.status = { runner: { seenAt: null }, request: null, frozen: false };
    render(<BackupsSection overview={overviewWith({ problem: null })} />);
    expect(screen.getByRole("button", { name: "Request backup now" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("No backup runner takes requests");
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

  it("asks an owner who turned them off before the runner knew to confirm it", async () => {
    const off = { since: NIGHT, confirmed: false, lastSuccessAt: NIGHT };
    const overview = overviewWith({ enabled: false, problem: null, off });
    render(<OverviewSection overview={overview} />);
    expect(screen.getByTestId("instance-overview")).toHaveTextContent("Needs attention");
    render(<BackupsSection overview={overview} />);
    expect(screen.getByTestId("instance-backup-off")).toHaveTextContent(
      "the backup runner ignored that",
    );
    await userEvent.click(screen.getByRole("button", { name: "Keep them off" }));
    expect(mock.mutate).toHaveBeenCalledWith({ enabled: false });
  });

  it("shows since when they are off, and that the runner skipped one", () => {
    const runner = { seenAt: Date.now(), skippedAt: NIGHT };
    mock.status = { runner, request: null, frozen: false };
    const off = { since: NIGHT, confirmed: true, lastSuccessAt: null };
    const overview = overviewWith({ enabled: false, problem: null, off });
    render(<OverviewSection overview={overview} />);
    expect(screen.getByTestId("instance-overview")).toHaveTextContent("have been off since");
    expect(screen.getByTestId("instance-overview")).not.toHaveTextContent("Needs attention");
    render(<BackupsSection overview={overview} />);
    expect(screen.getByTestId("instance-backup-off")).toHaveTextContent("last skipped one at");
    expect(screen.queryByRole("button", { name: "Keep them off" })).toBeNull();
    // A requested backup still works.
    expect(screen.getByRole("button", { name: "Request backup now" })).toBeEnabled();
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
