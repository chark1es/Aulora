import { createHash } from "node:crypto";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  deleteHushModel,
  downloadHushModel,
  HUSH_MODEL,
  type HushModelSpec,
  hushModelRevision,
  hushModelStatus,
  loadHushModel,
  reportHushModelMissing,
  subscribeHushModel,
} from "../lib/voice/hush-model";

// Synthetic stand-in: the real model is never needed or committed.
const PAYLOAD = Uint8Array.from({ length: 5000 }, (_, i) => (i * 31) % 251);
const SPEC: HushModelSpec = {
  url: "https://example.test/model.tar.gz",
  bytes: PAYLOAD.byteLength,
  sha256: createHash("sha256").update(PAYLOAD).digest("hex"),
};

class FakeCache {
  entries = new Map<string, Uint8Array>();
  failPut = false;
  onPut: (() => void) | null = null;
  async match(url: string) {
    const hit = this.entries.get(url);
    return hit === undefined ? undefined : new Response(hit.slice());
  }
  async put(url: string, response: Response) {
    if (this.failPut) {
      throw new DOMException("quota", "QuotaExceededError");
    }
    this.entries.set(url, new Uint8Array(await response.arrayBuffer()));
    this.onPut?.();
  }
  async delete(url: string) {
    return this.entries.delete(url);
  }
}

let cache: FakeCache;

function streamOf(bytes: Uint8Array, chunk = 1000, failAfter?: number): ReadableStream<Uint8Array> {
  let offset = 0;
  return new ReadableStream({
    pull(controller) {
      if (failAfter !== undefined && offset >= failAfter) {
        controller.error(new TypeError("network lost"));
        return;
      }
      if (offset >= bytes.byteLength) {
        controller.close();
        return;
      }
      controller.enqueue(bytes.slice(offset, offset + chunk));
      offset += chunk;
    },
  });
}

function serve(body: ReadableStream<Uint8Array> | null, status = 200) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(body, { status })),
  );
}

beforeEach(() => {
  cache = new FakeCache();
  vi.stubGlobal("caches", {
    open: async () => cache,
    delete: async () => {
      cache.entries.clear();
      return true;
    },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the pinned model", () => {
  it("is pinned to a commit and a SHA-256", () => {
    expect(HUSH_MODEL.url).toMatch(/\/resolve\/[0-9a-f]{40}\/onnx\//);
    expect(HUSH_MODEL.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(HUSH_MODEL.bytes).toBe(8_558_968);
  });
});

describe("downloadHushModel", () => {
  it("stores a verified download, reporting progress, and then loads it back", async () => {
    serve(streamOf(PAYLOAD));
    const progress: number[] = [];
    await downloadHushModel((p) => progress.push(p), new AbortController().signal, SPEC);
    expect(progress.at(-1)).toBe(1);
    expect(progress).toEqual([...progress].sort((a, b) => a - b));
    expect(await hushModelStatus(SPEC)).toBe("ready");
    expect(await loadHushModel(SPEC)).toEqual(PAYLOAD);
    expect(fetch).toHaveBeenCalledWith(
      SPEC.url,
      expect.objectContaining({ credentials: "omit", referrerPolicy: "no-referrer" }),
    );
  });

  it("rejects a hash mismatch and stores nothing", async () => {
    const tampered = PAYLOAD.slice();
    tampered[10] = (tampered[10] ?? 0) ^ 0xff;
    serve(streamOf(tampered));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({
      reason: "integrity",
    });
    expect(cache.entries.size).toBe(0);
    expect(await hushModelStatus(SPEC)).toBe("missing");
  });

  it("rejects a truncated or oversized body and stores nothing", async () => {
    serve(streamOf(PAYLOAD.slice(0, 4000)));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "integrity" });
    serve(streamOf(new Uint8Array(6000)));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "integrity" });
    expect(cache.entries.size).toBe(0);
  });

  it("does not cache a download that fails part-way", async () => {
    serve(streamOf(PAYLOAD, 1000, 2000));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "network" });
    expect(cache.entries.size).toBe(0);
  });

  it("reports an HTTP error", async () => {
    serve(null, 404);
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "network", message: expect.stringContaining("404") });
  });

  it("rejects with the abort reason and stores nothing when cancelled", async () => {
    const controller = new AbortController();
    serve(streamOf(PAYLOAD, 500));
    const result = downloadHushModel(
      (p) => {
        if (p > 0.2) {
          controller.abort();
        }
      },
      controller.signal,
      SPEC,
    );
    await expect(result).rejects.toBeDefined();
    expect(controller.signal.aborted).toBe(true);
    expect(cache.entries.size).toBe(0);
  });

  it("stores nothing when cancelled after the download was verified", async () => {
    const controller = new AbortController();
    serve(streamOf(PAYLOAD));
    const digest = crypto.subtle.digest.bind(crypto.subtle);
    const spy = vi.spyOn(crypto.subtle, "digest").mockImplementation(async (...args) => {
      const result = await digest(...args);
      controller.abort(new Error("cancelled"));
      return result;
    });
    try {
      await expect(downloadHushModel(() => {}, controller.signal, SPEC)).rejects.toThrow(
        "cancelled",
      );
    } finally {
      spy.mockRestore();
    }
    expect(cache.entries.size).toBe(0);
  });

  it("removes the entry when cancelled while it is being written", async () => {
    const controller = new AbortController();
    cache.onPut = () => controller.abort(new Error("cancelled"));
    serve(streamOf(PAYLOAD));
    await expect(downloadHushModel(() => {}, controller.signal, SPEC)).rejects.toThrow("cancelled");
    expect(cache.entries.size).toBe(0);
    expect(await hushModelStatus(SPEC)).toBe("missing");
  });

  it("bumps its revision when the model is stored or deleted", async () => {
    const before = hushModelRevision();
    serve(streamOf(PAYLOAD));
    await downloadHushModel(() => {}, new AbortController().signal, SPEC);
    expect(hushModelRevision()).toBe(before + 1);
    await deleteHushModel();
    expect(hushModelRevision()).toBe(before + 2);
  });

  it("keeps a successful retry when a cancelled download resumes afterwards", async () => {
    const first = new AbortController();
    let release: (value: FakeCache) => void = () => {};
    const slowOpen = new Promise<FakeCache>((resolve) => {
      release = resolve;
    });
    const open = vi.fn().mockReturnValueOnce(slowOpen).mockResolvedValue(cache);
    vi.stubGlobal("caches", { open, delete: async () => true });
    serve(streamOf(PAYLOAD));
    const cancelled = downloadHushModel(() => {}, first.signal, SPEC);
    const rejected = expect(cancelled).rejects.toThrow("cancelled");
    await vi.waitFor(() => expect(open).toHaveBeenCalledTimes(1));
    first.abort(new Error("cancelled"));

    serve(streamOf(PAYLOAD));
    await downloadHushModel(() => {}, new AbortController().signal, SPEC);
    expect(cache.entries.size).toBe(1);

    release(cache);
    await rejected;
    expect(cache.entries.size).toBe(1);
    expect(await hushModelStatus(SPEC)).toBe("ready");
  });

  it("does not delete an existing entry when cancelled while the store is opening", async () => {
    const controller = new AbortController();
    cache.entries.set(SPEC.url, PAYLOAD);
    let release: (value: FakeCache) => void = () => {};
    const slowOpen = new Promise<FakeCache>((resolve) => {
      release = resolve;
    });
    const open = vi.fn().mockReturnValueOnce(slowOpen);
    vi.stubGlobal("caches", { open, delete: async () => true });
    serve(streamOf(PAYLOAD));
    const cancelled = downloadHushModel(() => {}, controller.signal, SPEC);
    const rejected = expect(cancelled).rejects.toThrow("cancelled");
    await vi.waitFor(() => expect(open).toHaveBeenCalledTimes(1));
    controller.abort(new Error("cancelled"));
    release(cache);
    await rejected;
    expect(cache.entries.has(SPEC.url)).toBe(true);
  });

  it("removes a cancelled entry when the retry fails before it stored anything", async () => {
    const first = new AbortController();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let writing = false;
    const put = cache.put.bind(cache);
    cache.put = async (url, response) => {
      writing = true;
      await gate;
      await put(url, response);
    };
    const open = vi.fn().mockResolvedValueOnce(cache).mockRejectedValue(new Error("no space"));
    vi.stubGlobal("caches", { open, delete: async () => true });
    serve(streamOf(PAYLOAD));
    const cancelled = downloadHushModel(() => {}, first.signal, SPEC);
    const rejected = expect(cancelled).rejects.toThrow("cancelled");
    await vi.waitFor(() => expect(writing).toBe(true));
    first.abort(new Error("cancelled"));

    serve(streamOf(PAYLOAD));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "storage" });

    release();
    await rejected;
    expect(cache.entries.size).toBe(0);
  });

  it("reports a storage failure instead of pretending it worked", async () => {
    cache.failPut = true;
    serve(streamOf(PAYLOAD));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "storage" });
    expect(await hushModelStatus(SPEC)).toBe("missing");
  });
});

describe("loadHushModel", () => {
  it("re-verifies the stored bytes and drops a corrupt entry", async () => {
    const corrupt = PAYLOAD.slice();
    corrupt[0] = (corrupt[0] ?? 0) ^ 1;
    cache.entries.set(SPEC.url, corrupt);
    expect(await loadHushModel(SPEC)).toBeNull();
    expect(cache.entries.has(SPEC.url)).toBe(false);
  });

  it("is null when nothing is stored", async () => {
    expect(await loadHushModel(SPEC)).toBeNull();
    expect(await hushModelStatus(SPEC)).toBe("missing");
  });
});

describe("deleteHushModel", () => {
  it("removes the stored model", async () => {
    cache.entries.set(SPEC.url, PAYLOAD);
    await deleteHushModel();
    expect(await hushModelStatus(SPEC)).toBe("missing");
  });
});

describe("deleteHushModel failures", () => {
  it("rethrows and leaves the revision alone when the store cannot be deleted", async () => {
    vi.stubGlobal("caches", {
      open: async () => cache,
      delete: async () => {
        throw new Error("blocked");
      },
    });
    const before = hushModelRevision();
    await expect(deleteHushModel()).rejects.toThrow("blocked");
    expect(hushModelRevision()).toBe(before);
  });
});

describe("subscribeHushModel", () => {
  it("notifies on a successful download and delete, and when the model is reported missing", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeHushModel(listener);
    serve(streamOf(PAYLOAD));
    await downloadHushModel(() => {}, new AbortController().signal, SPEC);
    expect(listener).toHaveBeenCalledTimes(1);
    await deleteHushModel();
    expect(listener).toHaveBeenCalledTimes(2);

    const before = hushModelRevision();
    reportHushModelMissing();
    expect(listener).toHaveBeenCalledTimes(3);
    // A report must not change the revision: that would reopen the microphone in a loop.
    expect(hushModelRevision()).toBe(before);

    unsubscribe();
    reportHushModelMissing();
    expect(listener).toHaveBeenCalledTimes(3);
  });

  it("does not notify when a download fails or a delete is refused", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeHushModel(listener);
    serve(streamOf(PAYLOAD), 500);
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toBeDefined();
    vi.stubGlobal("caches", {
      open: async () => cache,
      delete: async () => {
        throw new Error("blocked");
      },
    });
    await expect(deleteHushModel()).rejects.toThrow("blocked");
    expect(listener).not.toHaveBeenCalled();
    unsubscribe();
  });

  it("does not notify when the status is read", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeHushModel(listener);
    await hushModelStatus(SPEC);
    await loadHushModel(SPEC);
    expect(listener).not.toHaveBeenCalled();
    unsubscribe();
  });
});

describe("without Cache Storage", () => {
  it("reports unavailable and refuses to download", async () => {
    vi.stubGlobal("caches", undefined);
    expect(await hushModelStatus(SPEC)).toBe("unavailable");
    expect(await loadHushModel(SPEC)).toBeNull();
    serve(streamOf(PAYLOAD));
    await expect(
      downloadHushModel(() => {}, new AbortController().signal, SPEC),
    ).rejects.toMatchObject({ reason: "storage" });
    expect(fetch).not.toHaveBeenCalled();
    await expect(deleteHushModel()).resolves.toBeUndefined();
  });
});
