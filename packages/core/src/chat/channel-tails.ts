import type { MessagePayload, Paginated } from "./port";

type Page = Paginated<MessagePayload>;
type Listener = (page: Page) => void;

interface Tail {
  latest?: Page;
  off: () => void;
}

/**
 * Keep the last conversation's newest page live for a quick switch back.
 * Only the selected channel publishes to the reader. History, typing and
 * read cursors belong to the active view and never enter this cache.
 */
export class ChannelTails {
  private readonly tails = new Map<string, Tail>();
  private active: { id: string; listener: Listener } | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly watch: (id: string, listener: Listener) => () => void,
    private readonly onBackground?: (id: string, page: Page) => void,
  ) {}

  /** Supply the first render before the new reader effects attach. */
  peek(id: string): Page | undefined {
    return this.tails.get(id)?.latest;
  }

  select(id: string, listener: Listener): void {
    clearTimeout(this.timer);
    const previous = this.active?.id;
    this.active = { id, listener };
    for (const key of this.tails.keys()) {
      if (key !== id && key !== previous) this.release(key);
    }
    if (previous !== undefined && previous !== id) {
      this.timer = setTimeout(() => this.release(previous), 60_000);
    }

    const cached = this.tails.get(id);
    if (cached) {
      if (cached.latest !== undefined) listener(cached.latest);
      return;
    }
    const tail: Tail = { off: () => {} };
    this.tails.set(id, tail);
    tail.off = this.watch(id, (page) => {
      if (this.tails.get(id) !== tail) return;
      tail.latest = page;
      if (this.active?.id === id) this.active.listener(page);
      else this.onBackground?.(id, page);
    });
  }

  private release(id: string): void {
    const tail = this.tails.get(id);
    this.tails.delete(id);
    tail?.off();
  }

  clear(): void {
    clearTimeout(this.timer);
    this.active = undefined;
    for (const id of this.tails.keys()) this.release(id);
  }
}
