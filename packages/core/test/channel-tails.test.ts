import { expect, it, vi } from "vitest";
import { ChannelTails } from "../src/chat/index.js";

it("unsubscribes when the first synchronous page closes the reader", () => {
  const off = vi.fn();
  const tails = new ChannelTails((_id, publish) => {
    publish({ page: [], isDone: true, continueCursor: "" });
    return off;
  });

  tails.select("general", () => {
    tails.clear();
  });
  expect(tails.peek("general")).toBeUndefined();
  expect(off).toHaveBeenCalledOnce();
});
