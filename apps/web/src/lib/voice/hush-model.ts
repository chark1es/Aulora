/**
 * The optional "Voice isolation" model. Aulora does not ship it: the user
 * chooses to download it once, from Hugging Face, and it is kept on their
 * device in Cache Storage.
 *
 * Hush (weya-ai/hush, Apache-2.0) is a DeepFilterNet3-style speech-enhancement
 * model fine-tuned at 16 kHz to remove background speakers as well as noise.
 * The download is pinned to one commit and checked against a SHA-256, so what
 * runs is exactly the file that was reviewed, whatever the host serves.
 */

/** Pinned upstream revision of `weya-ai/hush`. */
export const HUSH_MODEL_URL =
  "https://huggingface.co/weya-ai/hush/resolve/a55d932cbf6344d284ac985f21e7f6e5bc4d38a5/onnx/advanced_dfnet16k_model_best_onnx.tar.gz";
export const HUSH_MODEL_BYTES = 8_558_968;
export const HUSH_MODEL_SHA256 = "45632ccaa82b71bb743d6caa7c78e983fe2f2790a3af7f6ec48e6ed7ba085df6";
/** Shown to the user, matching {@link HUSH_MODEL_BYTES}. */
export const HUSH_MODEL_SIZE_LABEL = "8.6 MB";
const CACHE_NAME = "aulora-hush-model-v1";

/** What identifies the model file; a parameter only so tests can use small synthetic data. */
export interface HushModelSpec {
  readonly url: string;
  readonly bytes: number;
  readonly sha256: string;
}

export const HUSH_MODEL: HushModelSpec = {
  url: HUSH_MODEL_URL,
  bytes: HUSH_MODEL_BYTES,
  sha256: HUSH_MODEL_SHA256,
};

export type HushModelStatus = "ready" | "missing" | "unavailable";

/** A download failure with a message that is safe to show. */
export class HushModelError extends Error {
  constructor(
    message: string,
    readonly reason: "network" | "integrity" | "storage",
  ) {
    super(message);
    this.name = "HushModelError";
  }
}

function cacheStorage(): CacheStorage | null {
  try {
    return typeof caches === "undefined" ? null : caches;
  } catch {
    return null;
  }
}

/** Whether the model can be kept on this device at all. */
export function hushModelStorageAvailable(): boolean {
  return cacheStorage() !== null && typeof crypto !== "undefined" && crypto.subtle !== undefined;
}

async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  let hex = "";
  for (const byte of digest) {
    hex += byte.toString(16).padStart(2, "0");
  }
  return hex;
}

async function matchesModel(bytes: Uint8Array<ArrayBuffer>, spec: HushModelSpec): Promise<boolean> {
  return bytes.byteLength === spec.bytes && (await sha256Hex(bytes)) === spec.sha256;
}

/**
 * The downloaded model, re-verified against the pinned hash, or `null` when it
 * is missing, unreadable or does not match (a bad entry is removed).
 */
export async function loadHushModel(
  spec: HushModelSpec = HUSH_MODEL,
): Promise<Uint8Array<ArrayBuffer> | null> {
  const storage = cacheStorage();
  if (storage === null || typeof crypto === "undefined" || crypto.subtle === undefined) {
    return null;
  }
  try {
    const cache = await storage.open(CACHE_NAME);
    const hit = await cache.match(spec.url);
    if (hit === undefined) {
      return null;
    }
    const bytes = new Uint8Array(await hit.arrayBuffer());
    if (await matchesModel(bytes, spec)) {
      return bytes;
    }
    await cache.delete(spec.url);
    return null;
  } catch {
    return null;
  }
}

export async function hushModelStatus(spec: HushModelSpec = HUSH_MODEL): Promise<HushModelStatus> {
  if (!hushModelStorageAvailable()) {
    return "unavailable";
  }
  return (await loadHushModel(spec)) === null ? "missing" : "ready";
}

let modelRevision = 0;
const modelListeners = new Set<() => void>();

/** Calls `listener` when the stored model is added, removed or found missing. */
export function subscribeHushModel(listener: () => void): () => void {
  modelListeners.add(listener);
  return () => {
    modelListeners.delete(listener);
  };
}

function notifyHushModel(): void {
  for (const listener of [...modelListeners]) {
    listener();
  }
}

/**
 * Tells listeners the model was needed and was not there, e.g. the browser
 * evicted its cache. It leaves the revision alone: bumping it would change the
 * microphone key and reopen the microphone over and over.
 */
export function reportHushModelMissing(): void {
  notifyHushModel();
}
/** Counts downloads that began storing, and which one last stored successfully. */
let storeGeneration = 0;
let storedGeneration = 0;

/**
 * Bumped whenever the stored model is added or removed, so a microphone opened
 * against the old state can tell it is out of date.
 */
export function hushModelRevision(): number {
  return modelRevision;
}

/** Removes the downloaded model from this device. */
export async function deleteHushModel(): Promise<void> {
  const storage = cacheStorage();
  if (storage === null) {
    return;
  }
  // A failure is rethrown so the caller does not report a removal that did not happen.
  await storage.delete(CACHE_NAME);
  modelRevision += 1;
  notifyHushModel();
}

async function readBody(
  response: Response,
  spec: HushModelSpec,
  onProgress: (fraction: number) => void,
  signal: AbortSignal,
): Promise<Uint8Array<ArrayBuffer>> {
  const bytes = new Uint8Array(spec.bytes);
  let received = 0;
  const take = (chunk: Uint8Array) => {
    if (received + chunk.byteLength > spec.bytes) {
      throw new HushModelError("The download was larger than expected.", "integrity");
    }
    bytes.set(chunk, received);
    received += chunk.byteLength;
    onProgress(received / spec.bytes);
  };
  if (response.body === null) {
    take(new Uint8Array(await response.arrayBuffer()));
  } else {
    const reader = response.body.getReader();
    try {
      for (;;) {
        signal.throwIfAborted();
        const { done, value } = await reader.read();
        if (done) {
          break;
        }
        take(value);
      }
    } finally {
      void reader.cancel().catch(() => undefined);
    }
  }
  if (received !== spec.bytes) {
    throw new HushModelError("The download was incomplete.", "integrity");
  }
  return bytes;
}

/** Fetches the model file, reporting progress, without checking or storing it. */
async function fetchModelBytes(
  onProgress: (fraction: number) => void,
  signal: AbortSignal,
  spec: HushModelSpec,
): Promise<Uint8Array<ArrayBuffer>> {
  try {
    const response = await fetch(spec.url, {
      signal,
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
    if (!response.ok) {
      throw new HushModelError(`The download failed (HTTP ${response.status}).`, "network");
    }
    return await readBody(response, spec, onProgress, signal);
  } catch (error) {
    if (signal.aborted) {
      throw signal.reason ?? error;
    }
    if (error instanceof HushModelError) {
      throw error;
    }
    throw new HushModelError("Could not reach Hugging Face. Check your connection.", "network");
  }
}

/**
 * Downloads the model, checks its size and SHA-256, and stores it. Nothing is
 * stored unless the whole file verified. `onProgress` gets 0..1. Rejects with
 * the abort reason when `signal` aborts, and with a {@link HushModelError}
 * otherwise.
 */
export async function downloadHushModel(
  onProgress: (fraction: number) => void,
  signal: AbortSignal,
  spec: HushModelSpec = HUSH_MODEL,
): Promise<void> {
  const storage = cacheStorage();
  if (!hushModelStorageAvailable() || storage === null) {
    throw new HushModelError("This browser cannot keep the model on your device.", "storage");
  }
  const bytes = await fetchModelBytes(onProgress, signal, spec);
  if (!(await matchesModel(bytes, spec))) {
    throw new HushModelError(
      "The downloaded file did not match the expected checksum, so it was discarded.",
      "integrity",
    );
  }
  signal.throwIfAborted();
  let cache: Cache | null = null;
  let wrote = false;
  const mine = ++storeGeneration;
  try {
    cache = await storage.open(CACHE_NAME);
    signal.throwIfAborted();
    await cache.put(
      spec.url,
      new Response(bytes, { headers: { "content-type": "application/gzip" } }),
    );
    wrote = true;
  } catch {
    if (signal.aborted) {
      // Only an entry this download wrote is cleared, and only if no newer one has stored.
      if (wrote && storedGeneration < mine) {
        await cache?.delete(spec.url).catch(() => false);
      }
      throw signal.reason;
    }
    throw new HushModelError("There was not enough space to keep the model.", "storage");
  }
  if (signal.aborted) {
    // Cancelled while writing: a cancelled download must not leave the model stored.
    if (storedGeneration < mine) {
      await cache.delete(spec.url).catch(() => false);
    }
    throw signal.reason;
  }
  storedGeneration = mine;
  modelRevision += 1;
  notifyHushModel();
  onProgress(1);
}
