// One channel with a long history. The import takes a channel in one piece, and the
// bridge reads what every message has left behind, so both have to manage a large one.

import { setTimeout as sleep } from "node:timers/promises";
import { each, must, mutation, query, Refused, send } from "./bridge-rehearsal-client.mjs";

/** Written by one person, one after the other, so that their order is known. */
export const BLOCK = 100;
/** At the same time. More only wait for each other in the engine. */
const WRITERS = 16;
/** 2.0 stops counting there, and shows "99+". */
const MOST_UNREAD = 100;

/** How many messages the channel gets, always whole blocks. */
export function wantedMessages(value = "50000") {
  const wanted = Number(value);
  must(Number.isInteger(wanted) && wanted >= 1000, `REHEARSAL_LARGE is no number: ${value}`);
  return Math.ceil(wanted / BLOCK) * BLOCK;
}

/** Message `index` of a block. The first has a thread of two, and is quoted once. */
export function planned(block, index) {
  const words = "Synthetic words ✓ é 日本 ".repeat((block * 7 + index) % 13);
  const body = `Message ${index} of block ${block}. ${words}`.trim();
  if (index === 25 || index === 50) return { body, extra: "threadRootId" };
  return index === 75 ? { body, extra: "replyToId" } : { body, extra: null };
}

/** Under load the engine refuses a write now and then, and has stored nothing of it. */
async function patiently(work) {
  for (let left = 5; ; left--) {
    try {
      return await work();
    } catch (error) {
      if (!(error instanceof Refused) || left === 0) throw error;
      await sleep(1000);
    }
  }
}

/** `reader` has read half of it. */
export async function seedLarge(state, reader) {
  const { owner, people } = state;
  const wanted = wantedMessages(process.env.REHEARSAL_LARGE);
  const channel = await mutation(owner, "channels:create", { kind: "text", name: "large" });
  // Two of the first ten are banned.
  const writers = people.slice(10);
  const blocks = Array.from({ length: wanted / BLOCK }, (_, block) => block);
  const roots = [];
  const startedAt = Date.now();
  let written = 0;
  const write = async (block) => {
    for (let index = 0; index < BLOCK; index++) {
      const { body, extra } = planned(block, index);
      // Replies come from somebody else.
      const author = writers[(block + (extra === null ? 0 : 1)) % writers.length];
      const more = extra === null ? {} : { [extra]: roots[block] };
      const id = await patiently(() => send(state, author, channel, body, more));
      if (index === 0) roots[block] = id;
      written++;
      if (written % 5000 === 0) {
        const seconds = Math.round((Date.now() - startedAt) / 1000);
        console.log(`${written} of ${wanted} messages after ${seconds} seconds`);
      }
    }
  };
  await each(blocks, write, WRITERS);
  const readUpTo = roots[Math.floor(roots.length / 2)];
  await mutation(reader, "readStates:set", { channelId: channel, lastReadMessageId: readUpTo });
  state.large = { channel, roots, readUpTo };
}

/** On 1.x. The messages themselves are read with those of the other channels. */
export async function checkLarge(state, reader) {
  const { channel, readUpTo } = state.large;
  const mark = await query(reader, "readStates:get", { channelId: channel });
  must(mark?.lastReadMessageId === readUpTo, "the read mark in the large channel moved");
}

/** On 2.0. `history` has every message outside of threads by its ID. */
export async function checkMovedLarge(state, { outsider, careful }, history) {
  const { channel, roots, readUpTo } = state.large;
  const sent = state.messages.filter(({ channelId }) => channelId === channel);
  const outside = sent.filter(({ threadRootId }) => threadRootId === null);
  must(
    history.size === outside.length,
    `the large channel has ${history.size} messages and not ${outside.length}`,
  );
  // Those of a block were sent one after the other.
  const last = new Map();
  for (const { id, body } of outside) {
    const [, block] = /of block (\d+)\./.exec(body);
    const found = history.get(id);
    must(found?.body === body, `message ${id} changed or is missing`);
    must(found.seq > (last.get(block) ?? 0), `message ${id} is at another place`);
    last.set(block, found.seq);
  }
  for (const root of roots) {
    must(history.get(root).replies?.count === 2, `the thread of ${root} lost a reply`);
  }
  const quotes = outside.filter(({ replyToId }) => replyToId !== null);
  must(quotes.length === roots.length, "not every block has its quote");
  for (const { id, replyToId } of quotes) {
    must(history.get(id).replyTo?.id === replyToId, `the quote in ${id} leads elsewhere`);
  }
  for (const root of [roots[0], readUpTo, roots.at(-1)]) {
    const { replies } = await outsider.query("chat.thread", {
      thread: root,
      from: { type: "oldest" },
    });
    const wanted = sent.filter(({ threadRootId }) => threadRootId === root).map(({ id }) => id);
    must(
      JSON.stringify(replies.messages.map(({ id }) => id)) === JSON.stringify(wanted),
      `the thread of ${root} has other replies`,
    );
  }
  const [mark] = await careful.query("chat.unread", { channels: [channel] });
  must(mark?.read === history.get(readUpTo).seq, "the read mark in the large channel moved");
  must(mark.unread === MOST_UNREAD, `${mark.unread} messages count as unread`);
  console.log(`${sent.length} messages of one channel are there, in their order`);
}
