import { imageDecodeBytes, imageMime } from "./project-media.js";
import type { SpriteFrameMetadata } from "./project-sprite.js";
import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";

export interface ClientBackgroundBitmapLease {
  readonly bitmap: ImageBitmap;
  readonly sourceX: number;
  readonly sourceY: number;
  release(): void;
}

type BitmapReader = (signal: AbortSignal) => Promise<Uint8Array | null>;
type ImageDimensions = (data: Uint8Array) => readonly [number, number] | null;
type Crop = { x: number; y: number; width: number; height: number };

class ParentDimensionsChanged extends Error {}

interface SharedInput {
  readonly controller: AbortController;
  promise: Promise<Uint8Array | null>;
  waiters: number;
}

interface BitmapEntry {
  readonly key: string;
  readonly path: string;
  readonly pixels: number;
  readonly crop: Crop | null;
  readonly controller: AbortController;
  promise: Promise<ImageBitmap | null>;
  bitmap: ImageBitmap | null;
  references: number;
  settled: boolean;
  stale: boolean;
  freed: boolean;
}

export class ClientBackgroundBitmapCache {
  readonly paths = new WeakMap<SpriteFrameMetadata, string>();
  readonly #entries = new Map<string, BitmapEntry>();
  readonly #drawPaths = new Map<string, true>();
  readonly #drawInputs = new Map<string, number>();
  readonly #inputs = new Map<string, Set<AbortController>>();
  readonly #reads = new Map<string, SharedInput>();
  readonly #waiters = new Set<() => void>();
  readonly #maxEntries: number;
  readonly #maxPixels: number;
  readonly #dimensions: ImageDimensions | undefined;
  readonly #trustCapturedDimensions: boolean;
  #allocatedEntries = 0;
  #allocatedPixels = 0;
  #disposed = false;

  constructor(maxEntries = 32, maxPixels = 32 * 1024 * 1024, dimensions?: ImageDimensions, trustCapturedDimensions = false) {
    if (!Number.isSafeInteger(maxEntries) || maxEntries <= 0 ||
        !Number.isSafeInteger(maxPixels) || maxPixels <= 0) {
      throw new RangeError("invalid client background bitmap budget");
    }
    this.#maxEntries = maxEntries;
    this.#maxPixels = maxPixels;
    this.#dimensions = dimensions;
    this.#trustCapturedDimensions = trustCapturedDimensions;
  }

  canRender(frame: SpriteFrameMetadata): boolean {
    const width = Math.max(0, Math.min(frame.sourceWidth, frame.cropX + frame.cropWidth) - Math.max(0, frame.cropX));
    const height = Math.max(0, Math.min(frame.sourceHeight, frame.cropY + frame.cropHeight) - Math.max(0, frame.cropY));
    return width * height <= this.#maxPixels;
  }

  async acquire(
    frame: SpriteFrameMetadata,
    path: string,
    read: BitmapReader,
    signal?: AbortSignal,
    retainForDraw = false,
  ): Promise<ClientBackgroundBitmapLease | null> {
    signal?.throwIfAborted();
    if (this.#disposed) return null;
    const { cropX, cropY, cropWidth, cropHeight, sourceWidth, sourceHeight } = frame;
    const sourcePixels = sourceWidth * sourceHeight;
    if (!Number.isSafeInteger(cropX) || !Number.isSafeInteger(cropY) ||
        !Number.isSafeInteger(cropWidth) || !Number.isSafeInteger(cropHeight) ||
        !Number.isSafeInteger(sourceWidth) || !Number.isSafeInteger(sourceHeight) ||
        cropWidth <= 0 || cropHeight <= 0 || sourceWidth <= 0 || sourceHeight <= 0) return null;
    const crop = this.crop(frame);
    if (!crop) return null;
    if (retainForDraw) {
      this.#drawPaths.delete(path);
      this.#drawPaths.set(path, true);
      if (this.#drawPaths.size > this.#maxEntries) this.#drawPaths.delete(this.#drawPaths.keys().next().value!);
    }
    const cropPixels = crop.width * crop.height;
    this.paths.set(frame, path);
    const fullKey = JSON.stringify(["full", path, sourceWidth, sourceHeight]);
    const cropKey = JSON.stringify(["crop", path, cropX, cropY, cropWidth, cropHeight, sourceWidth, sourceHeight]);
    const fullCandidate = Number.isSafeInteger(sourceWidth) && Number.isSafeInteger(sourceHeight) &&
      sourceWidth > 0 && sourceHeight > 0 && Number.isSafeInteger(sourcePixels) && sourcePixels <= this.#maxPixels;
    const controller = new AbortController();
    let inputs = this.#inputs.get(path);
    if (!inputs) {
      inputs = new Set();
      this.#inputs.set(path, inputs);
    }
    inputs.add(controller);
    const linked = linkAbortSignals(controller.signal, signal);
    if (retainForDraw) this.#drawInputs.set(path, (this.#drawInputs.get(path) ?? 0) + 1);
    let bytes: Uint8Array | null | undefined;
    let forceCrop = !fullCandidate || (!this.#dimensions && !this.#trustCapturedDimensions);
    try {
      for (;;) {
        linked.signal.throwIfAborted();
        if (this.#disposed) return null;
        let entry = (!forceCrop && this.#entries.get(fullKey)) || this.#entries.get(cropKey);
        if (entry) {
          this.#entries.delete(entry.key);
          this.#entries.set(entry.key, entry);
        } else {
          if (bytes === undefined) {
            if (!this.canFit(cropPixels)) {
              await this.waitForRoom(linked.signal);
              continue;
            }
            bytes = await this.readBytes(path, read, linked.signal);
            linked.signal.throwIfAborted();
            if (!bytes) return null;
            continue;
          }
          if (!bytes) return null;
          if (!forceCrop) {
            let dimensions: readonly [number, number] | null = null;
            try { dimensions = this.#dimensions?.(bytes) ?? null; } catch {}
            if (dimensions ? dimensions[0] !== sourceWidth || dimensions[1] !== sourceHeight : !this.#trustCapturedDimensions) {
              forceCrop = true;
              continue;
            }
          }
          const full = !forceCrop;
          if (full && !this.canFit(sourcePixels) && this.canFit(cropPixels)) {
            forceCrop = true;
            continue;
          }
          const pixels = full ? sourcePixels : cropPixels;
          if (!this.makeRoom(pixels)) {
            await this.waitForRoom(linked.signal);
            continue;
          }
          const created: BitmapEntry = {
            key: full ? fullKey : cropKey,
            path,
            pixels,
            crop: full ? null : crop,
            controller: new AbortController(),
            promise: Promise.resolve(null),
            bitmap: null,
            references: 0,
            settled: false,
            stale: false,
            freed: false,
          };
          entry = created;
          this.#entries.set(created.key, created);
          this.#allocatedEntries += 1;
          this.#allocatedPixels += pixels;
          created.promise = this.decode(frame, path, bytes, created.crop, created.controller.signal)
            .then((bitmap) => {
              if (!bitmap || created.stale) {
                bitmap?.close();
                this.retire(created, false);
                return null;
              }
              created.bitmap = bitmap;
              return bitmap;
            }, (error: unknown) => {
              this.retire(created, false);
              throw error;
            })
            .finally(() => {
              created.settled = true;
              this.freeIfUnused(created);
            });
          void created.promise.catch(() => undefined);
        }
        try {
          return await this.borrow(entry, frame, linked.signal);
        } catch (error) {
          if (!(error instanceof ParentDimensionsChanged)) throw error;
          forceCrop = true;
        }
      }
    } catch (error) {
      if (controller.signal.aborted && !signal?.aborted) return null;
      throw error;
    } finally {
      linked.cleanup();
      inputs.delete(controller);
      if (inputs.size === 0 && this.#inputs.get(path) === inputs) this.#inputs.delete(path);
      if (retainForDraw) {
        const remaining = (this.#drawInputs.get(path) ?? 1) - 1;
        if (remaining) this.#drawInputs.set(path, remaining);
        else this.#drawInputs.delete(path);
      }
    }
  }

  invalidate(path: string): void {
    this.#drawPaths.delete(path);
    this.cancelInputs(path);
    for (const entry of this.#entries.values()) {
      if (entry.path === path) this.retire(entry);
    }
    this.wakeWaiters();
  }

  retain(paths: ReadonlySet<string>): void {
    for (const path of this.#inputs.keys()) {
      if (!paths.has(path) && !this.#drawPaths.has(path) && !this.#drawInputs.has(path)) this.cancelInputs(path);
    }
    for (const entry of this.#entries.values()) {
      if (!paths.has(entry.path) && !this.#drawPaths.has(entry.path) && !this.#drawInputs.has(entry.path)) this.retire(entry);
    }
    this.wakeWaiters();
  }

  clear(): void {
    this.#drawPaths.clear();
    for (const path of this.#inputs.keys()) this.cancelInputs(path);
    for (const entry of this.#entries.values()) this.retire(entry);
    this.wakeWaiters();
  }

  dispose(): void {
    this.#disposed = true;
    this.clear();
  }

  private cancelInputs(path: string): void {
    const inputs = this.#inputs.get(path);
    if (!inputs) return;
    this.#inputs.delete(path);
    for (const controller of inputs) controller.abort();
    const shared = this.#reads.get(path);
    if (shared) {
      this.#reads.delete(path);
      shared.controller.abort();
    }
  }

  private async readBytes(path: string, read: BitmapReader, signal: AbortSignal): Promise<Uint8Array | null> {
    let shared = this.#reads.get(path);
    while (!shared && this.#reads.size >= this.#maxEntries) {
      await this.waitForRoom(signal);
      signal.throwIfAborted();
      shared = this.#reads.get(path);
    }
    if (!shared) {
      const controller = new AbortController();
      const created: SharedInput = { controller, promise: Promise.resolve(null), waiters: 0 };
      shared = created;
      this.#reads.set(path, created);
      created.promise = abortableHostWait(
        Promise.resolve().then(() => read(controller.signal)),
        controller.signal,
      ).finally(() => {
        if (this.#reads.get(path) === created) this.#reads.delete(path);
        this.wakeWaiters();
      });
      void created.promise.catch(() => undefined);
    }
    shared.waiters += 1;
    try {
      return await abortableHostWait(shared.promise, signal);
    } finally {
      shared.waiters -= 1;
      if (shared.waiters === 0 && this.#reads.get(path) === shared) {
        this.#reads.delete(path);
        shared.controller.abort();
      }
    }
  }

  private async decode(
    frame: SpriteFrameMetadata,
    path: string,
    data: Uint8Array,
    crop: Crop | null,
    signal: AbortSignal,
  ): Promise<ImageBitmap | null> {
    signal.throwIfAborted();
    const blob = new Blob([Uint8Array.from(imageDecodeBytes(data)).buffer], { type: imageMime(path) });
    try {
      const bitmap = crop
        ? await createImageBitmap(blob, crop.x, crop.y, crop.width, crop.height, { colorSpaceConversion: "none" })
        : await createImageBitmap(blob, { colorSpaceConversion: "none" });
      if (signal.aborted) {
        bitmap.close();
        return null;
      }
      if (!crop && (bitmap.width !== frame.sourceWidth || bitmap.height !== frame.sourceHeight)) {
        bitmap.close();
        throw new ParentDimensionsChanged();
      }
      return bitmap;
    } catch (error) {
      signal.throwIfAborted();
      throw error;
    }
  }

  private async borrow(
    entry: BitmapEntry,
    frame: SpriteFrameMetadata,
    signal?: AbortSignal,
  ): Promise<ClientBackgroundBitmapLease | null> {
    entry.references += 1;
    const linked = linkAbortSignals(entry.controller.signal, signal);
    try {
      const bitmap = await abortableHostWait(entry.promise, linked.signal);
      if (!bitmap || entry.stale) {
        this.release(entry);
        return null;
      }
      let released = false;
      return {
        bitmap,
        sourceX: frame.cropX - (entry.crop?.x ?? 0),
        sourceY: frame.cropY - (entry.crop?.y ?? 0),
        release: () => {
          if (released) return;
          released = true;
          this.release(entry);
        },
      };
    } catch (error) {
      this.release(entry);
      if (entry.stale && !signal?.aborted && entry.controller.signal.aborted) return null;
      throw error;
    } finally {
      linked.cleanup();
    }
  }

  private crop(frame: SpriteFrameMetadata): Crop | null {
    const left = Math.max(0, frame.cropX);
    const top = Math.max(0, frame.cropY);
    const right = Math.min(frame.sourceWidth, frame.cropX + frame.cropWidth);
    const bottom = Math.min(frame.sourceHeight, frame.cropY + frame.cropHeight);
    if (left >= right || top >= bottom) return null;
    const padded: Crop = {
      x: Math.max(0, left - 1),
      y: Math.max(0, top - 1),
      width: Math.min(frame.sourceWidth, right + 1) - Math.max(0, left - 1),
      height: Math.min(frame.sourceHeight, bottom + 1) - Math.max(0, top - 1),
    };
    if (padded.width * padded.height <= this.#maxPixels) return padded;
    const crop = { x: left, y: top, width: right - left, height: bottom - top };
    return crop.width * crop.height <= this.#maxPixels ? crop : null;
  }

  private canFit(pixels: number): boolean {
    let entries = this.#allocatedEntries;
    let used = this.#allocatedPixels;
    if (entries < this.#maxEntries && used + pixels <= this.#maxPixels) return true;
    for (const entry of this.#entries.values()) {
      if (entry.references !== 0 || !entry.settled) continue;
      entries -= 1;
      used -= entry.pixels;
      if (entries < this.#maxEntries && used + pixels <= this.#maxPixels) return true;
    }
    return false;
  }

  private makeRoom(pixels: number): boolean {
    while (this.#allocatedEntries >= this.#maxEntries ||
           this.#allocatedPixels + pixels > this.#maxPixels) {
      const victim = [...this.#entries.values()].find((entry) => entry.references === 0);
      if (!victim) return false;
      this.retire(victim);
    }
    return true;
  }

  private retire(entry: BitmapEntry, cancel = true): void {
    if (entry.stale) return;
    entry.stale = true;
    if (this.#entries.get(entry.key) === entry) this.#entries.delete(entry.key);
    if (cancel) entry.controller.abort();
    this.freeIfUnused(entry);
  }

  private release(entry: BitmapEntry): void {
    entry.references -= 1;
    if (entry.references === 0 && !entry.settled) this.retire(entry);
    this.freeIfUnused(entry);
    this.wakeWaiters();
  }

  private freeIfUnused(entry: BitmapEntry): void {
    if (entry.freed || !entry.stale || !entry.settled || entry.references > 0) return;
    entry.freed = true;
    entry.bitmap?.close();
    entry.bitmap = null;
    this.#allocatedEntries -= 1;
    this.#allocatedPixels -= entry.pixels;
    this.wakeWaiters();
  }

  private async waitForRoom(signal?: AbortSignal): Promise<void> {
    let wake!: () => void;
    const waiting = new Promise<void>((resolve) => { wake = resolve; });
    this.#waiters.add(wake);
    try {
      await abortableHostWait(waiting, signal);
    } finally {
      this.#waiters.delete(wake);
    }
  }

  private wakeWaiters(): void {
    for (const wake of this.#waiters) wake();
    this.#waiters.clear();
  }
}
