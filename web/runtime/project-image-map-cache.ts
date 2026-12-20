import { Sha256 } from "./sha256.js";

import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";
import { decodeImageColors, imageColorMapAllocationBytes, sampleImageArgb, type ImageColorMap } from "./project-image-map.js";

const EAGER_COLOR_PLANES = 16;
const DIRECT_COLOR_SAMPLES = 2;

export class ImageMapSourceUnavailable extends Error {}

function colorMapBytes(colors: ImageColorMap): number {
  return colors.pixels.byteLength + (colors.known?.byteLength ?? 0);
}

export interface ImageMapSource {
  readonly path: string;
  readonly digest: Uint8Array;
  readonly width: number;
  readonly height: number;
  readonly epoch: number;
  data: Uint8Array | null;
  colors: ImageColorMap | null;
  pending: Promise<ImageColorMap | null> | null;
  attempted: boolean;
  pinned: number;
  retired: boolean;
}

interface ImageMapCheckpoint {
  owner: object;
  epoch: number;
  generation: number;
  sources: Array<[string, ImageMapSource]>;
  raw: Array<[ImageMapSource, Uint8Array]>;
  colors: Array<[ImageMapSource, ImageColorMap]>;
}

interface SharedRead<T> {
  controller: AbortController;
  promise: Promise<T>;
  waiters: number;
  settled: boolean;
}

export class ImageMapCache {
  readonly #identity = {};
  readonly #read: (path: string, signal?: AbortSignal) => Promise<Uint8Array | null>;
  readonly #rawLimit: number;
  readonly #colorLimit: number;
  readonly #sources = new Map<string, ImageMapSource>();
  readonly #references = new Map<ImageMapSource, number>();
  readonly #raw = new Map<ImageMapSource, true>();
  readonly #colors = new Map<ImageMapSource, true>();
  readonly #owned = new WeakSet<ImageMapSource>();
  readonly #captures = new Map<string, SharedRead<{ source: ImageMapSource; data: Uint8Array } | null>>();
  readonly #reads = new Map<ImageMapSource, SharedRead<Uint8Array>>();
  #samples = new WeakMap<ImageMapSource, Map<string, SharedRead<number | null>>>();
  #lastArgb = new WeakMap<ImageMapSource, { x: number; y: number; value: number; samples: number }>();
  #rawBytes = 0;
  #colorBytes = 0;
  #epoch = 0;
  #revision = 0;
  #controller = new AbortController();

  constructor(
    read: (path: string, signal?: AbortSignal) => Promise<Uint8Array | null>,
    rawLimit = 64 * 1024 * 1024,
    colorLimit = 64 * 1024 * 1024,
  ) {
    this.#read = read;
    this.#rawLimit = rawLimit;
    this.#colorLimit = colorLimit;
  }

  has(path: string, generation: number): boolean {
    const key = this.key(path, generation);
    return this.#sources.has(key) || this.#captures.has(key);
  }

  async dimensions(path: string, generation: number): Promise<readonly [number, number] | null> {
    const key = this.key(path, generation);
    const source = this.#sources.get(key) ?? (await this.#captures.get(key)?.promise)?.source;
    return source ? [source.width, source.height] : null;
  }

  async capture(path: string, generation: number, width: number, height: number, signal?: AbortSignal, initial?: Uint8Array): Promise<{ source: ImageMapSource; data: Uint8Array } | null> {
    signal?.throwIfAborted();
    const key = this.key(path, generation);
    const previous = this.#sources.get(key);
    if (previous) return { source: previous, data: await this.data(previous, signal, initial) };
    return this.sharedRead(this.#captures, key, async (ownerSignal) => {
      const epoch = this.#epoch;
      const revision = this.#revision;
      const bytes = initial ?? await this.#read(path, ownerSignal);
      ownerSignal.throwIfAborted();
      if (!bytes) return null;
      const data = Uint8Array.from(bytes);
      const digest = await imageDigest(data, ownerSignal);
      ownerSignal.throwIfAborted();
      if (epoch !== this.#epoch || revision !== this.#revision) throw new DOMException("Image map cache was reset", "AbortError");
      const existing = this.#sources.get(key);
      if (existing) return { source: existing, data: await this.data(existing, ownerSignal) };
      const source: ImageMapSource = { path, digest, width, height, epoch, data: null, colors: null, pending: null, attempted: false, pinned: 0, retired: false };
      this.#owned.add(source);
      this.setSource(key, source);
      this.trimSources();
      this.storeRaw(source, data);
      return { source, data };
    }, signal);
  }

  async sample(source: ImageMapSource, x: number, y: number, signal?: AbortSignal): Promise<number> {
    const color = await this.sampleValue(source, x, y, signal, true);
    return color === null ? 0xff_ffff : color & 0xff_ffff;
  }

  async sampleArgb(source: ImageMapSource, x: number, y: number, signal?: AbortSignal): Promise<number | null> {
    return this.sampleValue(source, x, y, signal, false);
  }

  private async sampleValue(source: ImageMapSource, x: number, y: number, signal: AbortSignal | undefined, eager: boolean): Promise<number | null> {
    const revision = this.#revision;
    this.assertCurrent(source, signal);
    const cached = this.colorAt(source, x, y);
    if (cached !== null) return cached;
    const last = this.#lastArgb.get(source);
    if (!eager && !source.retired && last?.x === x && last.y === y) return last.value;
    const data = await this.data(source, signal);
    this.assertRevision(revision);
    this.assertCurrent(source, signal);
    const expectedPixels = source.width * source.height;
    const expectedBytes = imageColorMapAllocationBytes(data, expectedPixels);
    const direct = !eager && expectedBytes > this.#colorLimit / EAGER_COLOR_PLANES &&
      (!last || last.samples < DIRECT_COLOR_SAMPLES && y < source.height / 2);
    if (!direct && !source.retired && !source.pending && !source.attempted && this.reserveColors(expectedBytes)) {
      source.pinned += 1;
      const epoch = this.#epoch;
      const ownerSignal = this.#controller.signal;
      source.pending = decodeImageColors(data, source.path, expectedPixels, ownerSignal, true)
        .then((colors) => {
          if (epoch !== this.#epoch || revision !== this.#revision) return null;
          source.attempted = true;
          const bytes = source.retired || !colors ? 0 : colorMapBytes(colors);
          this.#colorBytes -= expectedBytes - bytes;
          if (colors && !source.retired) {
            source.colors = colors;
            this.#colors.set(source, true);
          }
          return colors;
        })
        .catch((error: unknown) => {
          if (epoch === this.#epoch && revision === this.#revision) this.#colorBytes -= expectedBytes;
          throw error;
        })
        .finally(() => {
          if (revision === this.#revision) {
            source.pinned -= 1;
            source.pending = null;
            if (source.retired) this.retireSource(source);
          }
        });
    }
    if (source.pending) await abortableHostWait(source.pending, signal);
    this.assertRevision(revision);
    this.assertCurrent(source, signal);
    const color = this.colorAt(source, x, y);
    if (color !== null) return color;
    const colors = source.colors;
    let pending = this.#samples.get(source);
    if (!pending) {
      pending = new Map();
      this.#samples.set(source, pending);
    }
    const sampled = await this.sharedRead(pending, `${x},${y}`, (ownerSignal) =>
      sampleImageArgb(data, source.path, x, y, ownerSignal), signal);
    this.assertRevision(revision);
    this.assertCurrent(source, signal);
    if (sampled !== null && !source.retired && Number.isInteger(x) && Number.isInteger(y)) {
      this.#lastArgb.set(source, { x, y, value: sampled, samples: (last?.samples ?? 0) + 1 });
    }
    if (sampled !== null && colors && source.colors === colors && !source.retired &&
        Number.isInteger(x) && Number.isInteger(y) && x >= 0 && y >= 0 && x < colors.width && y < colors.height) {
      const index = y * colors.width + x;
      if (colors.known && !(colors.known[index >> 3]! & 1 << (index & 7))) {
        colors.pixels[index] = sampled;
        colors.known[index >> 3] = colors.known[index >> 3]! | 1 << (index & 7);
      }
    }
    return sampled;
  }

  checkpoint(generation: number): ImageMapCheckpoint {
    return {
      owner: this.#identity,
      epoch: this.#epoch,
      generation,
      sources: [...this.#sources],
      raw: [...this.#raw.keys()].map((source) => [source, source.data!]),
      colors: [...this.#colors.keys()].map((source) => [source, source.colors!]),
    };
  }

  private cloneSource(source: ImageMapSource): ImageMapSource {
    const copy: ImageMapSource = {
      path: source.path,
      digest: source.digest,
      width: source.width,
      height: source.height,
      epoch: this.#epoch,
      data: null,
      colors: null,
      pending: null,
      attempted: source.pending === null && source.attempted,
      pinned: 0,
      retired: false,
    };
    this.#owned.add(copy);
    return copy;
  }

  retainSource(previous: ImageMapCache, path: string, generation: number): void {
    const key = this.key(path, generation);
    const source = previous.#sources.get(key);
    if (!source || this.#sources.has(key)) return;
    const copy = this.cloneSource(source);
    this.setSource(key, copy);
    if (source.data) this.storeRaw(copy, source.data);
    this.trimSources();
  }

  fork(fromGeneration: number, toGeneration: number): ImageMapCache {
    const fork = new ImageMapCache(this.#read, this.#rawLimit, this.#colorLimit);
    const sources = new Map<ImageMapSource, ImageMapSource>();
    for (const [key, source] of this.#sources) {
      let copy = sources.get(source);
      if (!copy) {
        copy = fork.cloneSource(source);
        sources.set(source, copy);
      }
      fork.setSource(key, copy);
    }
    for (const source of this.#raw.keys()) {
      const copy = sources.get(source);
      if (copy && source.data) fork.storeRaw(copy, source.data);
    }
    for (const source of this.#colors.keys()) {
      const copy = sources.get(source);
      if (!copy || !source.colors) continue;
      copy.colors = { ...source.colors };
      copy.attempted = true;
      fork.#colors.set(copy, true);
      fork.#colorBytes += colorMapBytes(copy.colors);
    }
    for (const [key, source] of this.#sources) {
      if (!key.startsWith(`${fromGeneration}\0`)) continue;
      fork.setSource(fork.key(source.path, toGeneration), sources.get(source)!);
    }
    fork.trimSources();
    return fork;
  }

  restore(snapshot: ImageMapCheckpoint, generation: number): void {
    if (snapshot.owner !== this.#identity || snapshot.epoch !== this.#epoch) return;
    this.#controller.abort();
    this.#controller = new AbortController();
    this.#captures.clear();
    this.#reads.clear();
    this.#samples = new WeakMap();
    this.#lastArgb = new WeakMap();
    this.#revision += 1;
    const entries = new Set([...this.#sources.values(), ...this.#raw.keys(), ...this.#colors.keys(), ...snapshot.sources.map(([, source]) => source), ...snapshot.raw.map(([source]) => source), ...snapshot.colors.map(([source]) => source)]);
    for (const source of entries) {
      source.data = null;
      source.colors = null;
      source.pending = null;
      source.pinned = 0;
      source.attempted = false;
      source.retired = true;
    }
    this.#sources.clear();
    this.#references.clear();
    this.#raw.clear();
    this.#colors.clear();
    this.#rawBytes = 0;
    this.#colorBytes = 0;
    for (const [key, source] of snapshot.sources) {
      if (source.epoch !== this.#epoch) continue;
      source.retired = false;
      this.setSource(key, source);
    }
    for (const [key, source] of snapshot.sources) {
      if (source.epoch !== this.#epoch) continue;
      if (key.startsWith(`${snapshot.generation}\0`)) this.setSource(this.key(source.path, generation), source);
    }
    for (const [source, data] of snapshot.raw) {
      source.retired = false;
      this.storeRaw(source, data);
    }
    for (const [source, colors] of snapshot.colors) {
      source.retired = false;
      source.colors = colors;
      source.attempted = true;
      this.#colors.set(source, true);
      this.#colorBytes += colorMapBytes(colors);
    }
    this.trimSources();
  }

  clear(): void {
    this.#controller.abort();
    this.#controller = new AbortController();
    this.#captures.clear();
    this.#reads.clear();
    this.#samples = new WeakMap();
    this.#lastArgb = new WeakMap();
    this.#epoch += 1;
    this.#revision += 1;
    for (const source of this.#raw.keys()) source.data = null;
    for (const source of this.#colors.keys()) source.colors = null;
    this.#sources.clear();
    this.#references.clear();
    this.#raw.clear();
    this.#colors.clear();
    this.#rawBytes = 0;
    this.#colorBytes = 0;
  }

  private key(path: string, generation: number): string {
    return `${generation}\0${path}`;
  }

  private assertCurrent(source: ImageMapSource, signal?: AbortSignal): void {
    signal?.throwIfAborted();
    if (!this.#owned.has(source) || source.epoch !== this.#epoch) throw new DOMException("Image map cache was cleared", "AbortError");
  }

  private assertRevision(revision: number): void {
    if (revision !== this.#revision) throw new DOMException("Image map cache was reset", "AbortError");
  }

  private sharedRead<K, T>(
    reads: Map<K, SharedRead<T>>,
    key: K,
    load: (signal: AbortSignal) => Promise<T>,
    signal?: AbortSignal,
  ): Promise<T> {
    signal?.throwIfAborted();
    let shared = reads.get(key);
    if (!shared) {
      const controller = new AbortController();
      const linked = linkAbortSignals(this.#controller.signal, controller.signal);
      const entry: SharedRead<T> = { controller, promise: Promise.resolve(undefined as T), waiters: 0, settled: false };
      entry.promise = Promise.resolve().then(() => {
        linked.signal.throwIfAborted();
        return abortableHostWait(load(linked.signal), linked.signal);
      }).finally(() => {
        entry.settled = true;
        linked.cleanup();
        if (reads.get(key) === entry) reads.delete(key);
      });
      reads.set(key, entry);
      shared = entry;
    }
    const entry = shared;
    entry.waiters += 1;
    return abortableHostWait(entry.promise, signal).finally(() => {
      entry.waiters -= 1;
      if (entry.waiters === 0 && !entry.settled && reads.get(key) === entry) {
        reads.delete(key);
        entry.controller.abort();
      }
    });
  }

  private async data(source: ImageMapSource, signal?: AbortSignal, initial?: Uint8Array): Promise<Uint8Array> {
    const revision = this.#revision;
    this.assertCurrent(source, signal);
    if (source.data) {
      this.#raw.delete(source);
      this.#raw.set(source, true);
      return source.data;
    }
    return this.sharedRead(this.#reads, source, async (ownerSignal) => {
      const value = initial ?? await this.#read(source.path, ownerSignal);
      ownerSignal.throwIfAborted();
      if (!value) throw new ImageMapSourceUnavailable("Image map source is unavailable: " + source.path);
      const data = Uint8Array.from(value);
      const digest = await imageDigest(data, ownerSignal);
      this.assertRevision(revision);
      this.assertCurrent(source, ownerSignal);
      if (digest.length !== source.digest.length || digest.some((byte, index) => byte !== source.digest[index])) {
        throw new ImageMapSourceUnavailable("Image map source changed; reload resources: " + source.path);
      }
      this.storeRaw(source, data);
      return data;
    }, signal);
  }

  private storeRaw(source: ImageMapSource, data: Uint8Array): void {
    if (source.retired || source.data || data.byteLength > this.#rawLimit) return;
    while (this.#rawBytes + data.byteLength > this.#rawLimit) {
      const victim = [...this.#raw.keys()].find((entry) => entry.pinned === 0);
      if (!victim) return;
      this.#raw.delete(victim);
      this.#rawBytes -= victim.data!.byteLength;
      victim.data = null;
    }
    source.data = data;
    this.#raw.set(source, true);
    this.#rawBytes += data.byteLength;
  }

  private colorAt(source: ImageMapSource, x: number, y: number): number | null {
    const colors = source.colors;
    if (!colors) return null;
    this.#colors.delete(source);
    this.#colors.set(source, true);
    if (x < 0 || y < 0 || x >= colors.width || y >= colors.height) return 0xff_ffff;
    const index = y * colors.width + x;
    const color = colors.pixels[index];
    if (color === undefined || colors.known && !(colors.known[index >> 3]! & 1 << (index & 7))) return null;
    return color;
  }

  private reserveColors(bytes: number): boolean {
    if (!Number.isSafeInteger(bytes) || bytes <= 0 || bytes > this.#colorLimit) return false;
    while (this.#colorBytes + bytes > this.#colorLimit) {
      const victim = this.#colors.keys().next().value as ImageMapSource | undefined;
      if (!victim) return false;
      this.#colors.delete(victim);
      this.#colorBytes -= colorMapBytes(victim.colors!);
      victim.colors = null;
      victim.attempted = false;
    }
    this.#colorBytes += bytes;
    return true;
  }

  private trimSources(): void {
    while (this.#sources.size > 4096) {
      const key = this.#sources.keys().next().value as string | undefined;
      if (key === undefined) break;
      const source = this.#sources.get(key)!;
      this.#sources.delete(key);
      const remaining = this.#references.get(source)! - 1;
      if (remaining) this.#references.set(source, remaining);
      else {
        this.#references.delete(source);
        source.retired = true;
        this.retireSource(source);
      }
    }
  }

  private setSource(key: string, source: ImageMapSource): void {
    const previous = this.#sources.get(key);
    if (previous === source) return;
    if (previous) {
      const remaining = this.#references.get(previous)! - 1;
      if (remaining) this.#references.set(previous, remaining);
      else {
        this.#references.delete(previous);
        previous.retired = true;
        this.retireSource(previous);
      }
    }
    this.#sources.set(key, source);
    this.#references.set(source, (this.#references.get(source) ?? 0) + 1);
  }

  private retireSource(source: ImageMapSource): void {
    this.#lastArgb.delete(source);
    if (!source.pinned && source.data) {
      this.#raw.delete(source);
      this.#rawBytes -= source.data.byteLength;
      source.data = null;
    }
    if (source.colors) {
      this.#colors.delete(source);
      this.#colorBytes -= colorMapBytes(source.colors);
      source.colors = null;
    }
    source.attempted = false;
  }
}

async function imageDigest(data: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
  signal?.throwIfAborted();
  if (!globalThis.crypto?.subtle) return new Sha256().update(data).digest();
  const input = data.buffer instanceof ArrayBuffer ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : Uint8Array.from(data);
  return new Uint8Array(await abortableHostWait(crypto.subtle.digest("SHA-256", input), signal));
}
