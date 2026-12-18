import type { BackgroundSpriteImage } from "./project.js";
import { cancelResponseBody } from "./provider-http.js";
import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";
import { spriteKey } from "./sprite-key.js";

interface BackgroundLayer {
  name: string;
  depth: bigint;
  opacity: number;
  order: number;
  sprite: BackgroundSpriteImage;
  bitmap: ImageBitmap;
  pixels: number;
}

const MAX_BACKGROUND_LAYERS = 64;
const MAX_BACKGROUND_PIXELS = 4096 * 4096 * 2;

export interface BackgroundResourceReloadTransaction {
  current(): boolean;
  commit(): boolean;
  rollback(): void;
}

export class BackgroundRenderer {
  readonly #canvas: HTMLCanvasElement;
  readonly #console: HTMLElement;
  readonly #playfield: HTMLElement;
  readonly #resolve: (
    name: string,
    signal?: AbortSignal,
  ) => Promise<BackgroundSpriteImage | null>;
  readonly #observer: ResizeObserver;
  readonly #layers: BackgroundLayer[] = [];
  #order = 0;
  #epoch = 0;
  #mutation = 0;
  #pixels = 0;
  #pendingLayers = 0;
  #reservedPixels = 0;
  #redraw = true;
  #presented = false;
  readonly #disposeController = new AbortController();

  constructor(
    canvas: HTMLCanvasElement,
    consoleElement: HTMLElement,
    playfield: HTMLElement,
    resolve: (
      name: string,
      signal?: AbortSignal,
    ) => Promise<BackgroundSpriteImage | null>,
  ) {
    this.#canvas = canvas;
    this.#console = consoleElement;
    this.#playfield = playfield;
    this.#resolve = resolve;
    this.#observer = new ResizeObserver(() => this.render());
    this.#observer.observe(consoleElement);
    this.#observer.observe(playfield);
    globalThis.addEventListener("resize", this.render);
    this.render();
  }

  async set(
    name: string,
    depth: bigint | number,
    opacity: bigint | number,
    current: () => boolean = () => true,
    signal?: AbortSignal,
  ): Promise<void> {
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    try {
      linked.signal.throwIfAborted();
    } catch (error) {
      linked.cleanup();
      throw error;
    }
    if (!current()) {
      linked.cleanup();
      return;
    }
    if (this.#layers.length + this.#pendingLayers >= MAX_BACKGROUND_LAYERS) {
      linked.cleanup();
      throw new Error(`background image layer limit (${MAX_BACKGROUND_LAYERS}) is exhausted`);
    }
    this.#pendingLayers += 1;
    const epoch = this.#epoch;
    try {
      const sprite = await abortableHostWait(
        this.#resolve(name, linked.signal),
        linked.signal,
      );
      if (!sprite || epoch !== this.#epoch || !current()) return;
      let bitmap: ImageBitmap;
      try {
        const response = await fetch(sprite.url, { signal: linked.signal });
        if (!response.ok) {
          cancelResponseBody(response);
          return;
        }
        const blobOperation = response.blob();
        let blob: Blob;
        try {
          blob = await abortableHostWait(blobOperation, linked.signal);
        } catch (error) {
          void blobOperation.catch(() => undefined);
          void response.body?.cancel().catch(() => undefined);
          throw error;
        }
        bitmap = await abortableHostWait(
          createImageBitmap(blob),
          linked.signal,
          (late) => late.close(),
        );
      } catch {
        linked.signal.throwIfAborted();
        return;
      }
      if (epoch !== this.#epoch || !current() || linked.signal.aborted) {
        bitmap.close();
        return;
      }
      const pixels = imageBitmapPixels(bitmap);
      if (
        pixels === null ||
        this.#pixels + this.#reservedPixels + pixels > MAX_BACKGROUND_PIXELS
      ) {
        bitmap.close();
        throw new Error(`background image pixel limit (${MAX_BACKGROUND_PIXELS}) is exhausted`);
      }
      this.#reservedPixels += pixels;
      try {
        if (epoch !== this.#epoch || !current() || linked.signal.aborted) {
          bitmap.close();
          return;
        }
        this.#layers.push({
          name: sprite.name,
          depth: integer(depth),
          opacity: alpha(opacity),
          order: this.#order++,
          sprite,
          bitmap,
          pixels,
        });
        this.#pixels += pixels;
        this.#layers.sort((left, right) =>
          left.depth === right.depth
            ? left.order - right.order
            : left.depth > right.depth
              ? -1
              : 1,
        );
        this.#mutation += 1;
        this.render();
      } finally {
        this.#reservedPixels -= pixels;
      }
    } catch (error) {
      if (this.#disposeController.signal.aborted && !signal?.aborted) return;
      throw error;
    } finally {
      this.#pendingLayers -= 1;
      linked.cleanup();
    }
  }

  remove(name: string): void {
    const key = spriteKey(name);
    const index = this.#layers.findIndex(
      (layer) => spriteKey(layer.name) === key,
    );
    if (index < 0) throw new Error(`background image is not active: ${name}`);
    const removed = this.#layers[index];
    removed?.bitmap.close();
    this.#pixels -= removed?.pixels ?? 0;
    this.#layers.splice(index, 1);
    this.#mutation += 1;
    this.render();
  }

  clear(): void {
    for (const layer of this.#layers) layer.bitmap.close();
    if (this.#layers.length) this.#mutation += 1;
    this.#layers.length = 0;
    this.#pixels = 0;
    this.render();
  }

  async prepareResourceReload(
    signal?: AbortSignal,
  ): Promise<BackgroundResourceReloadTransaction | null> {
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    const epoch = this.#epoch;
    const mutation = this.#mutation;
    const layers = [...this.#layers];
    const loaded: Array<{
      sprite: BackgroundSpriteImage;
      bitmap: ImageBitmap;
      pixels: number;
    }> = [];
    let loadedPixels = 0;
    try {
      linked.signal.throwIfAborted();
      for (const layer of layers) {
        const sprite = await abortableHostWait(
          this.#resolve(layer.name, linked.signal),
          linked.signal,
        );
        if (!sprite) throw new Error(`background image is unavailable: ${layer.name}`);
        const responseOperation = fetch(sprite.url, { signal: linked.signal });
        let response: Response;
        try {
          response = await abortableHostWait(responseOperation, linked.signal);
        } catch (error) {
          void responseOperation.then(
            (value) => value.body?.cancel().catch(() => undefined),
            () => undefined,
          );
          throw error;
        }
        if (!response.ok) {
          cancelResponseBody(response);
          throw new Error(`background image failed to load: ${layer.name}`);
        }
        const blobOperation = response.blob();
        let blob: Blob;
        try {
          blob = await abortableHostWait(blobOperation, linked.signal);
        } catch (error) {
          void blobOperation.catch(() => undefined);
          void response.body?.cancel().catch(() => undefined);
          throw error;
        }
        const bitmapOperation = Promise.resolve().then(() => createImageBitmap(blob));
        let bitmap: ImageBitmap;
        try {
          bitmap = await abortableHostWait(bitmapOperation, linked.signal);
        } catch (error) {
          void bitmapOperation.then(
            (value) => value.close(),
            () => undefined,
          );
          throw error;
        }
        try {
          linked.signal.throwIfAborted();
        } catch (error) {
          bitmap.close();
          throw error;
        }
        const pixels = imageBitmapPixels(bitmap);
        if (pixels === null || loadedPixels + pixels > MAX_BACKGROUND_PIXELS) {
          bitmap.close();
          throw new Error(`background image pixel limit (${MAX_BACKGROUND_PIXELS}) is exhausted`);
        }
        loadedPixels += pixels;
        loaded.push({ sprite, bitmap, pixels });
      }
    } catch (error) {
      for (const value of loaded) value.bitmap.close();
      linked.cleanup();
      throw error;
    }
    linked.cleanup();
    if (
      epoch !== this.#epoch ||
      mutation !== this.#mutation ||
      layers.length !== this.#layers.length ||
      layers.some((layer, index) => layer !== this.#layers[index])
    ) {
      for (const value of loaded) value.bitmap.close();
      return null;
    }
    let settled = false;
    const current = () =>
      !settled &&
      !signal?.aborted &&
      epoch === this.#epoch &&
      mutation === this.#mutation &&
      layers.length === this.#layers.length &&
      layers.every((layer, index) => layer === this.#layers[index]);
    const rollback = (): void => {
      if (settled) return;
      settled = true;
      for (const value of loaded) value.bitmap.close();
    };
    return {
      current,
      commit: () => {
        if (settled) return false;
        if (!current()) {
          rollback();
          return false;
        }
        settled = true;
        const previous = this.#layers.map((layer) => layer.bitmap);
        this.#layers.splice(0, this.#layers.length, ...layers.map((layer, index) => {
          const next = loaded[index]!;
          return {
            ...layer,
            sprite: next.sprite,
            bitmap: next.bitmap,
            pixels: next.pixels,
          };
        }));
        this.#pixels = loadedPixels;
        this.#mutation += 1;
        for (const bitmap of previous) bitmap.close();
        this.render();
        return true;
      },
      rollback,
    };
  }

  async reloadResources(signal?: AbortSignal): Promise<boolean> {
    const transaction = await this.prepareResourceReload(signal);
    return transaction?.commit() ?? false;
  }

  async beginReplay(signal?: AbortSignal): Promise<{ rollback(): void; commit(): void }> {
    const epoch = this.#epoch;
    const mutation = this.#mutation;
    const layers: BackgroundLayer[] = [];
    try {
      for (const layer of this.#layers) {
        signal?.throwIfAborted();
        const bitmap = await abortableHostWait(createImageBitmap(layer.bitmap), signal, (late) => late.close());
        layers.push({ ...layer, sprite: { ...layer.sprite }, bitmap });
      }
      signal?.throwIfAborted();
      if (epoch !== this.#epoch || mutation !== this.#mutation) {
        throw new Error("backgrounds changed during replay setup");
      }
    } catch (error) {
      for (const layer of layers) layer.bitmap.close();
      throw error;
    }
    const order = this.#order;
    const pixels = this.#pixels;
    let active = true;
    const release = (): void => {
      for (const layer of layers) layer.bitmap.close();
      layers.length = 0;
    };
    return {
      commit: () => {
        if (!active) return;
        active = false;
        release();
      },
      rollback: () => {
        if (!active) return;
        active = false;
        if (epoch !== this.#epoch) {
          release();
          return;
        }
        this.#epoch += 1;
        for (const layer of this.#layers) layer.bitmap.close();
        this.#layers.splice(0, this.#layers.length, ...layers);
        layers.length = 0;
        this.#order = order;
        this.#pixels = pixels;
        this.#mutation += 1;
        this.render();
      },
    };
  }

  dispose(): void {
    this.#epoch += 1;
    this.#disposeController.abort();
    this.#observer.disconnect();
    globalThis.removeEventListener("resize", this.render);
    this.#redraw = true;
    this.clear();
  }

  setRedraw(enabled: boolean, checkpoint = false): void {
    const changed = this.#redraw !== enabled;
    this.#redraw = enabled;
    if (changed && enabled && !checkpoint) this.render();
  }

  present(): void {
    if (!this.#layers.length && !this.#presented) return;
    this.draw(true);
  }

  readonly render = (): void => this.draw(false);

  private draw(force: boolean): void {
    const consoleRect = this.#console.getBoundingClientRect();
    const playfieldRect = this.#playfield.getBoundingClientRect();
    const width = Math.max(0, consoleRect.width);
    const height = Math.max(0, consoleRect.height);
    this.#canvas.style.left = `${consoleRect.left - playfieldRect.left}px`;
    this.#canvas.style.top = `${consoleRect.top - playfieldRect.top}px`;
    this.#canvas.style.width = `${width}px`;
    this.#canvas.style.height = `${height}px`;
    if (!force && !this.#redraw) return;
    const scale = globalThis.devicePixelRatio || 1;
    const pixelWidth = Math.max(1, Math.round(width * scale));
    const pixelHeight = Math.max(1, Math.round(height * scale));
    if (this.#canvas.width !== pixelWidth) this.#canvas.width = pixelWidth;
    if (this.#canvas.height !== pixelHeight) this.#canvas.height = pixelHeight;
    const context = this.#canvas.getContext("2d");
    if (!context) return;
    context.setTransform(scale, 0, 0, scale, 0, 0);
    context.clearRect(0, 0, width, height);
    for (const layer of this.#layers) {
      const imageScale = Math.max(
        width / layer.sprite.baseWidth,
        height / layer.sprite.baseHeight,
      );
      const baseWidth = layer.sprite.baseWidth * imageScale;
      const offsetX = (width - baseWidth) / 2;
      context.save();
      context.globalAlpha = layer.opacity;
      context.drawImage(
        layer.bitmap,
        offsetX + layer.sprite.x * imageScale,
        layer.sprite.y * imageScale,
        layer.sprite.width * imageScale,
        layer.sprite.height * imageScale,
      );
      context.restore();
    }
    this.#console.classList.toggle("has-background-images", this.#layers.length > 0);
    this.#presented = this.#layers.length > 0;
  }
}

function integer(value: bigint | number): bigint {
  return typeof value === "bigint" ? value : BigInt(Math.trunc(value));
}

function alpha(value: bigint | number): number {
  const opacity = integer(value);
  if (opacity <= 0n) return 0;
  if (opacity >= 255n) return 1;
  return Number(opacity) / 255;
}

function imageBitmapPixels(bitmap: ImageBitmap): number | null {
  const { width, height } = bitmap;
  const pixels = width * height;
  return Number.isSafeInteger(width) &&
      Number.isSafeInteger(height) &&
      Number.isSafeInteger(pixels) &&
      width > 0 &&
      height > 0
    ? pixels
    : null;
}
