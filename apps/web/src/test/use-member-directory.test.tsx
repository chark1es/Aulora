import type { ChannelView, MessagePayload } from "@aulora/core";
import { renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useMemberDirectory } from "../lib/use-member-directory";

const fixture = vi.hoisted(() => ({
  client: {},
  rows: new Map<string, { userId: string; avatarUrl: string }[]>(),
  requests: [] as string[][],
}));
vi.mock("convex/react", () => ({
  useConvex: () => fixture.client,
  useQuery: (_query: unknown, args: { userIds: string[] } | "skip") => {
    if (args === "skip") return undefined;
    fixture.requests.push(args.userIds);
    return fixture.rows.get(args.userIds.join(","));
  },
}));
const channels: ChannelView[] = [
  {
    id: "dm1",
    categoryId: null,
    topic: null,
    name: "Direct message",
    archived: false,
    kind: "dm",
    memberIds: ["me", "bob"],
  },
];
const member = (userId: string) => ({ userId, avatarUrl: `/${userId}.png` });
const message = (authorId: string) =>
  ({ authorId, mentionUserIds: [] }) as unknown as MessagePayload;

it("keeps DM identities live and restores only requested authors until their new answer arrives", () => {
  fixture.rows.set("bob,me", [member("bob"), member("me")]);
  fixture.rows.set("ada", [member("ada")]);
  const { result, rerender } = renderHook(
    (ids: string[]) => useMemberDirectory("me", channels, undefined, ids.map(message)),
    { initialProps: ["ada"] },
  );
  expect(result.current).toEqual([member("bob"), member("me"), member("ada")]);
  fixture.rows.delete("ada");
  rerender([]);
  expect(result.current).toEqual([member("bob"), member("me")]);
  rerender(["ada", "zoe"]);
  expect(fixture.requests.slice(-2)).toEqual([
    ["bob", "me"],
    ["ada", "zoe"],
  ]);
  expect(result.current).toEqual([member("bob"), member("me"), member("ada")]);
  fixture.rows.set("ada,zoe", [member("zoe")]);
  rerender(["zoe", "ada"]);
  expect(result.current).toEqual([member("bob"), member("me"), member("zoe")]);
  rerender(["ada"]);
  expect(result.current).toEqual([member("bob"), member("me")]);
  fixture.client = {};
  fixture.rows.clear();
  rerender(["zoe"]);
  expect(result.current).toEqual([]);
});

it("caps the combined subscriptions after prioritizing sidebar and recent identities", () => {
  const messages = Array.from({ length: 3000 }, (_, i) => message(String(i)));
  renderHook(() => useMemberDirectory("me", channels, "profile", messages));
  const ids = fixture.requests.slice(-2).flat();
  expect(ids).toHaveLength(300);
  expect(ids).toContain("profile");
  expect(ids).toContain("2999");
  expect(ids).not.toContain("0");
});
