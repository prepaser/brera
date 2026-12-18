import { graphicsDimensionsAllowed, imageDecodeBytes, imageDimensionsAllowed, imageMime } from "./project-media.js";
import { abortableHostWait } from "./runtime-helpers.js";

let gl: WebGLRenderingContext | null | undefined;

export interface ImageColorMap {
  width: number;
  height: number;
  pixels: Uint32Array;
  known?: Uint8Array;
}

export interface ImageArgbRegion {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly sourceWidth: number;
  readonly sourceHeight: number;
  readonly pixels: Uint8ClampedArray<ArrayBuffer>;
  readonly known?: Uint8Array;
}

export const UNKNOWN_IMAGE_COLOR = 0xffff_ffff;

async function yieldDecoder(signal?: AbortSignal): Promise<void> {
  const channel = new MessageChannel();
  try {
    await abortableHostWait(new Promise<void>((resolve) => {
      channel.port1.onmessage = () => resolve();
      channel.port2.postMessage(null);
    }), signal);
  } finally {
    channel.port1.close();
    channel.port2.close();
  }
}

export function imageColorMapAllocationBytes(data: Uint8Array, pixels: number): number {
  return pixels * 4 + (isGif(data) ? Math.ceil(pixels / 8) : 0);
}

export async function decodeImageColors(data: Uint8Array, path: string, maxPixels: number, signal?: AbortSignal, argb = false): Promise<ImageColorMap | null> {
  signal?.throwIfAborted();
  if (isPng(data) || isGif(data)) {
    const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
    const width = isPng(data) && data.length >= 24 ? view.getUint32(16) : isGif(data) ? view.getUint16(6, true) : 0;
    const height = isPng(data) && data.length >= 24 ? view.getUint32(20) : isGif(data) ? view.getUint16(8, true) : 0;
    if (!imageDimensionsAllowed(width, height) || width * height > maxPixels) return null;
    const pixels = new Uint32Array(width * height);
    pixels.fill(UNKNOWN_IMAGE_COLOR);
    const known = argb && isGif(data) ? new Uint8Array(Math.ceil(pixels.length / 8)) : undefined;
    try {
      const result = isGif(data)
        ? await sampleGif(data, 0, 0, signal, pixels, argb, known)
        : typeof DecompressionStream === "undefined" ? null : await samplePng(data, 0, 0, signal, pixels, argb);
      if (result !== null) return { width, height, pixels, ...(known ? { known } : {}) };
    } catch {
      signal?.throwIfAborted();
    }
    return null;
  }
  try {
    const bitmap = await abortableHostWait(createImageBitmap(new Blob([new Uint8Array(imageDecodeBytes(data))], { type: imageMime(path) }), {
      premultiplyAlpha: "none",
      colorSpaceConversion: "none",
    }), signal, (late) => late.close());
    try {
      const { width, height } = bitmap;
      if (!imageDimensionsAllowed(width, height) || width * height > maxPixels) return null;
      try {
        if (gl === undefined || gl?.isContextLost()) gl = new OffscreenCanvas(1, 1).getContext("webgl", { alpha: true, premultipliedAlpha: false });
      } catch {
        gl = null;
      }
      if (!gl || gl.isContextLost()) return canvasImageColors(bitmap, signal, argb);
      const context = gl;
      let texture: WebGLTexture | null = null;
      let framebuffer: WebGLFramebuffer | null = null;
      try {
        texture = context.createTexture();
        framebuffer = context.createFramebuffer();
        if (texture && framebuffer) {
          context.bindTexture(context.TEXTURE_2D, texture);
          context.texImage2D(context.TEXTURE_2D, 0, context.RGBA, context.RGBA, context.UNSIGNED_BYTE, bitmap);
          context.bindFramebuffer(context.FRAMEBUFFER, framebuffer);
          context.framebufferTexture2D(context.FRAMEBUFFER, context.COLOR_ATTACHMENT0, context.TEXTURE_2D, texture, 0);
          if (context.checkFramebufferStatus(context.FRAMEBUFFER) === context.FRAMEBUFFER_COMPLETE) {
            const rgba = new Uint8Array(width * height * 4);
            context.readPixels(0, 0, width, height, context.RGBA, context.UNSIGNED_BYTE, rgba);
            const pixels = new Uint32Array(rgba.buffer);
            for (let index = 0; index < pixels.length; index += 1) {
              const offset = index * 4;
              pixels[index] = (argb ? rgba[offset + 3]! * 0x1000000 : 0) + rgba[offset]! * 0x10000 + rgba[offset + 1]! * 0x100 + rgba[offset + 2]!;
            }
            return { width, height, pixels };
          }
        }
      } catch {
        signal?.throwIfAborted();
      } finally {
        context.bindFramebuffer(context.FRAMEBUFFER, null);
        context.bindTexture(context.TEXTURE_2D, null);
        if (framebuffer) context.deleteFramebuffer(framebuffer);
        if (texture) context.deleteTexture(texture);
      }
      return canvasImageColors(bitmap, signal, argb);
    } finally {
      bitmap.close();
    }
  } catch {
    signal?.throwIfAborted();
    return null;
  }
}

function canvasImageColors(bitmap: ImageBitmap, signal?: AbortSignal, argb = false): ImageColorMap | null {
  const { width, height } = bitmap;
  const canvas = new OffscreenCanvas(width, height);
  try {
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return null;
    context.drawImage(bitmap, 0, 0);
    signal?.throwIfAborted();
    const rgba = context.getImageData(0, 0, width, height).data;
    const pixels = new Uint32Array(rgba.buffer, rgba.byteOffset, rgba.byteLength / 4);
    for (let index = 0; index < pixels.length; index += 1) {
      const offset = index * 4;
      pixels[index] = (argb ? rgba[offset + 3]! * 0x1000000 : 0) + rgba[offset]! * 0x10000 + rgba[offset + 1]! * 0x100 + rgba[offset + 2]!;
    }
    return { width, height, pixels };
  } finally {
    canvas.width = 1;
    canvas.height = 1;
  }
}

export async function sampleImageColor(data: Uint8Array, path: string, x: number, y: number, signal?: AbortSignal): Promise<number | null> {
  signal?.throwIfAborted();
  if (isGif(data)) {
    const color = await sampleGif(data, x, y, signal);
    if (color !== null) return color;
  }
  if (isPng(data) && typeof DecompressionStream !== "undefined") {
    try {
      const color = await samplePng(data, x, y, signal);
      if (color !== null) return color;
    } catch {
      signal?.throwIfAborted();
    }
  }
  return sampleBrowserColor(data, path, x, y, false, signal);
}

export async function sampleImageArgb(data: Uint8Array, path: string, x: number, y: number, signal?: AbortSignal): Promise<number | null> {
  signal?.throwIfAborted();
  if (isGif(data)) {
    const color = await sampleGif(data, x, y, signal, undefined, true);
    if (color !== null) return color;
  }
  if (isPng(data) && typeof DecompressionStream !== "undefined") {
    try {
      const color = await samplePng(data, x, y, signal, undefined, true);
      if (color !== null) return color;
    } catch {
      signal?.throwIfAborted();
    }
  }
  return sampleBrowserColor(data, path, x, y, true, signal);
}

export async function decodeImageArgbRegion(data: Uint8Array, x: number, y: number, width: number, height: number, signal?: AbortSignal): Promise<ImageArgbRegion | null> {
  if (!isGif(data)) return decodePngArgbRegion(data, x, y, width, height, signal);
  signal?.throwIfAborted();
  if (![x, y, width, height].every(Number.isSafeInteger)) return null;
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const sourceWidth = view.getUint16(6, true);
  const sourceHeight = view.getUint16(8, true);
  if (!imageDimensionsAllowed(sourceWidth, sourceHeight)) return null;
  const left = Math.max(0, Math.min(x, x + width));
  const top = Math.max(0, Math.min(y, y + height));
  const clippedWidth = Math.min(sourceWidth, Math.max(x, x + width)) - left;
  const clippedHeight = Math.min(sourceHeight, Math.max(y, y + height)) - top;
  if (!graphicsDimensionsAllowed(clippedWidth, clippedHeight)) return null;
  const region: ImageArgbRegion = { x: left, y: top, width: clippedWidth, height: clippedHeight, sourceWidth, sourceHeight, pixels: new Uint8ClampedArray(clippedWidth * clippedHeight * 4), known: new Uint8Array(Math.ceil(clippedWidth * clippedHeight / 8)) };
  return await sampleGif(data, left, top, signal, undefined, true, undefined, region) === null ? null : region;
}

export async function decodePngArgbRegion(
  data: Uint8Array,
  x: number,
  y: number,
  width: number,
  height: number,
  signal?: AbortSignal,
): Promise<ImageArgbRegion | null> {
  signal?.throwIfAborted();
  if (!isPng(data) || data.length < 24 || typeof DecompressionStream === "undefined" ||
      ![x, y, width, height].every(Number.isSafeInteger)) return null;
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const sourceWidth = view.getUint32(16);
  const sourceHeight = view.getUint32(20);
  if (!imageDimensionsAllowed(sourceWidth, sourceHeight)) return null;
  const left = Math.max(0, Math.min(x, x + width));
  const top = Math.max(0, Math.min(y, y + height));
  const right = Math.min(sourceWidth, Math.max(x, x + width));
  const bottom = Math.min(sourceHeight, Math.max(y, y + height));
  const clippedWidth = right - left;
  const clippedHeight = bottom - top;
  if (!graphicsDimensionsAllowed(clippedWidth, clippedHeight)) return null;
  const region: ImageArgbRegion = {
    x: left,
    y: top,
    width: clippedWidth,
    height: clippedHeight,
    sourceWidth,
    sourceHeight,
    pixels: new Uint8ClampedArray(clippedWidth * clippedHeight * 4),
  };
  try {
    return await samplePng(data, left, top, signal, undefined, true, region) === null ? null : region;
  } catch {
    signal?.throwIfAborted();
    return null;
  }
}

async function sampleBrowserColor(data: Uint8Array, path: string, x: number, y: number, argb: boolean, signal?: AbortSignal): Promise<number | null> {
  try {
    const bitmap = await abortableHostWait(createImageBitmap(new Blob([new Uint8Array(imageDecodeBytes(data))], { type: imageMime(path) }), {
      premultiplyAlpha: "none",
      colorSpaceConversion: "none",
    }), signal, (late) => late.close());
    try {
      if (!imageDimensionsAllowed(bitmap.width, bitmap.height)) return null;
      if (x < 0 || y < 0 || x >= bitmap.width || y >= bitmap.height) return 0xff_ffff;
      try {
        if (gl === undefined || gl?.isContextLost()) gl = new OffscreenCanvas(1, 1).getContext("webgl", { alpha: true, premultipliedAlpha: false });
      } catch {
        gl = null;
      }
      const glContext = gl;
      if (glContext && !glContext.isContextLost()) {
        let texture: WebGLTexture | null = null;
        let framebuffer: WebGLFramebuffer | null = null;
        try {
          texture = glContext.createTexture();
          framebuffer = glContext.createFramebuffer();
          if (texture && framebuffer) {
            glContext.bindTexture(glContext.TEXTURE_2D, texture);
            glContext.texImage2D(glContext.TEXTURE_2D, 0, glContext.RGBA, glContext.RGBA, glContext.UNSIGNED_BYTE, bitmap);
            glContext.bindFramebuffer(glContext.FRAMEBUFFER, framebuffer);
            glContext.framebufferTexture2D(glContext.FRAMEBUFFER, glContext.COLOR_ATTACHMENT0, glContext.TEXTURE_2D, texture, 0);
          }
          if (texture && framebuffer && glContext.checkFramebufferStatus(glContext.FRAMEBUFFER) === glContext.FRAMEBUFFER_COMPLETE) {
            const pixel = new Uint8Array(4);
            glContext.readPixels(x, y, 1, 1, glContext.RGBA, glContext.UNSIGNED_BYTE, pixel);
            return (argb ? pixel[3]! * 0x1000000 : 0) + pixel[0]! * 0x10000 + pixel[1]! * 0x100 + pixel[2]!;
          }
        } catch {
          signal?.throwIfAborted();
        } finally {
          glContext.bindFramebuffer(glContext.FRAMEBUFFER, null);
          glContext.bindTexture(glContext.TEXTURE_2D, null);
          if (framebuffer) glContext.deleteFramebuffer(framebuffer);
          if (texture) glContext.deleteTexture(texture);
        }
      }
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d", { willReadFrequently: true });
      if (!context) return null;
      context.drawImage(bitmap, x, y, 1, 1, 0, 0, 1, 1);
      const [red = 0, green = 0, blue = 0, alpha = 0] = context.getImageData(0, 0, 1, 1).data;
      return (argb ? alpha * 0x1000000 : 0) + red * 0x10000 + green * 0x100 + blue;
    } finally {
      bitmap.close();
    }
  } catch {
    signal?.throwIfAborted();
    return null;
  }
}

function isPng(data: Uint8Array): boolean {
  return data.length >= 8 && [137, 80, 78, 71, 13, 10, 26, 10].every((byte, index) => data[index] === byte);
}

function isGif(data: Uint8Array): boolean {
  return data.length >= 13 && data[0] === 71 && data[1] === 73 && data[2] === 70 && data[3] === 56 && (data[4] === 55 || data[4] === 57) && data[5] === 97;
}

async function sampleGif(data: Uint8Array, x: number, y: number, signal?: AbortSignal, pixels?: Uint32Array, argb = false, known?: Uint8Array, region?: ImageArgbRegion): Promise<number | null> {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const width = view.getUint16(6, true);
  const height = view.getUint16(8, true);
  if (!imageDimensionsAllowed(width, height)) return null;
  if (x < 0 || y < 0 || x >= width || y >= height) return 0xff_ffff;
  let position = 13;
  let palette: Uint8Array | null = null;
  let transparent: number | null = null;
  const readPalette = (packed: number): Uint8Array | null => {
    if (!(packed & 0x80)) return null;
    const length = 3 * (2 << (packed & 7));
    if (position + length > data.length) throw new Error("truncated GIF palette");
    const result = data.subarray(position, position + length);
    position += length;
    return result;
  };
  try {
    palette = readPalette(data[10]!);
    while (position < data.length) {
      signal?.throwIfAborted();
      const marker = data[position++];
      if (marker === 0x3b) return null;
      if (marker === 0x21) {
        const label = data[position++];
        for (;;) {
          const size = data[position++];
          if (size === undefined || position + size > data.length) return null;
          if (size === 0) break;
          if (label === 0xf9 && size === 4) transparent = data[position]! & 1 ? data[position + 3]! : null;
          position += size;
        }
        continue;
      }
      if (marker !== 0x2c || position + 9 > data.length) return null;
      const left = view.getUint16(position, true);
      const top = view.getUint16(position + 2, true);
      const frameWidth = view.getUint16(position + 4, true);
      const frameHeight = view.getUint16(position + 6, true);
      const packed = data[position + 8]!;
      position += 9;
      palette = readPalette(packed) ?? palette;
      if (!palette || !imageDimensionsAllowed(frameWidth, frameHeight) || (!pixels && !region && (x < left || y < top || x >= left + frameWidth || y >= top + frameHeight))) return null;
      const minBits = data[position++];
      if (minBits === undefined || minBits < 2 || minBits > 8) return null;
      const chunks: Uint8Array[] = [];
      for (;;) {
        const size = data[position++];
        if (size === undefined || position + size > data.length) return null;
        if (size === 0) break;
        chunks.push(data.subarray(position, position + size));
        position += size;
      }
      let row = y - top;
      if (packed & 0x40) {
        let skipped = 0;
        for (const [start = 0, step = 1] of [[0, 8], [4, 8], [2, 4], [1, 2]]) {
          const count = Math.max(0, Math.ceil((frameHeight - start) / step));
          if (row >= start && (row - start) % step === 0) {
            row = skipped + (row - start) / step;
            break;
          }
          skipped += count;
        }
      }
      const target = row * frameWidth + x - left;
      const rows = packed & 0x40
        ? [[0, 8], [4, 8], [2, 4], [1, 2]].flatMap(([start = 0, step = 1]) => Array.from({ length: Math.max(0, Math.ceil((frameHeight - start) / step)) }, (_, index) => start + index * step))
        : null;
      const clear = 1 << minBits;
      const end = clear + 1;
      const prefix = new Uint16Array(4096);
      const suffix = new Uint8Array(4096);
      const stack = new Uint8Array(4097);
      let chunk = 0;
      let offset = 0;
      let bits = 0;
      let bitCount = 0;
      let codeBits = minBits + 1;
      let next = end + 1;
      let old = -1;
      let first = 0;
      let output = 0;
      let work = 0;
      for (;;) {
        if ((work++ & 65535) === 0) {
          signal?.throwIfAborted();
          if (work > 1) await abortableHostWait(new Promise<void>((resolve) => setTimeout(resolve, 0)), signal);
        }
        while (bitCount < codeBits) {
          while (chunk < chunks.length && offset >= chunks[chunk]!.length) { chunk += 1; offset = 0; }
          if (chunk >= chunks.length) return null;
          bits |= chunks[chunk]![offset++]! << bitCount;
          bitCount += 8;
        }
        let code = bits & ((1 << codeBits) - 1);
        bits >>>= codeBits;
        bitCount -= codeBits;
        if (code === clear) { codeBits = minBits + 1; next = end + 1; old = -1; continue; }
        if (code === end) return (pixels || region) && output === frameWidth * frameHeight ? 0 : null;
        const initial = code;
        let size = 0;
        if (code >= next) {
          if (code !== next || old < 0) return null;
          stack[size++] = first;
          code = old;
        }
        while (code >= clear) {
          if (code >= next || size >= 4096) return null;
          stack[size++] = suffix[code]!;
          code = prefix[code]!;
        }
        first = code;
        stack[size++] = first;
        while (size) {
          const index = stack[--size]!;
          const at = index * 3;
          if (at + 2 >= palette.length || output >= frameWidth * frameHeight) return null;
          const color = palette[at]! * 0x10000 + palette[at + 1]! * 0x100 + palette[at + 2]!;
          const value = (argb && index !== transparent ? 0xff000000 : 0) + color;
          if (pixels || region) {
            const frameRow = Math.floor(output / frameWidth);
            const column = left + output % frameWidth;
            const imageRow = top + (rows?.[frameRow] ?? frameRow);
            if (pixels && column < width && imageRow < height) {
              const pixel = imageRow * width + column;
              pixels[pixel] = value;
              if (known) known[pixel >> 3] = known[pixel >> 3]! | 1 << (pixel & 7);
            }
            if (region && column >= region.x && imageRow >= region.y && column < region.x + region.width && imageRow < region.y + region.height) {
              const offset = ((imageRow - region.y) * region.width + column - region.x) * 4;
              region.pixels[offset] = (value >>> 16) & 0xff;
              region.pixels[offset + 1] = (value >>> 8) & 0xff;
              region.pixels[offset + 2] = value & 0xff;
              region.pixels[offset + 3] = value >>> 24;
              if (region.known) {
                const pixel = offset / 4;
                region.known[pixel >> 3] = region.known[pixel >> 3]! | 1 << (pixel & 7);
              }
            }
          } else if (output === target) {
            return value;
          }
          output += 1;
          if ((output & 0x3ffff) === 0) await yieldDecoder(signal);
        }
        if (old >= 0 && next < 4096) {
          prefix[next] = old;
          suffix[next++] = first;
          if (next === 1 << codeBits && codeBits < 12) codeBits += 1;
        }
        old = initial;
      }
    }
  } catch {
    signal?.throwIfAborted();
  }
  return null;
}

class StreamBytes {
  readonly #reader: ReadableStreamDefaultReader<Uint8Array>;
  readonly #signal: AbortSignal | undefined;
  #chunk: Uint8Array<ArrayBufferLike> = new Uint8Array(0);
  #offset = 0;

  constructor(stream: ReadableStream<Uint8Array>, signal?: AbortSignal) {
    this.#reader = stream.getReader();
    this.#signal = signal;
  }

  async read(length: number): Promise<Uint8Array<ArrayBuffer>> {
    this.#signal?.throwIfAborted();
    const output = new Uint8Array(length);
    let position = 0;
    while (position < length) {
      if (this.#offset === this.#chunk.length) {
        const result = await abortableHostWait(this.#reader.read(), this.#signal);
        if (result.done) throw new Error("truncated PNG");
        this.#chunk = result.value;
        this.#offset = 0;
      }
      const count = Math.min(length - position, this.#chunk.length - this.#offset);
      output.set(this.#chunk.subarray(this.#offset, this.#offset + count), position);
      this.#offset += count;
      position += count;
    }
    return output;
  }

  async skip(length: number): Promise<void> {
    while (length > 0) {
      const count = Math.min(length, 65536);
      await this.read(count);
      length -= count;
    }
  }

  async close(): Promise<void> {
    await this.#reader.cancel().catch(() => undefined);
  }
}

async function samplePng(data: Uint8Array, x: number, y: number, signal?: AbortSignal, pixels?: Uint32Array, argb = false, region?: ImageArgbRegion): Promise<number | null> {
  const owned = data.buffer instanceof ArrayBuffer ? data as Uint8Array<ArrayBuffer> : new Uint8Array(data);
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  let width = 0;
  let height = 0;
  let depth = 0;
  let colorType = -1;
  let interlace = 0;
  let palette: Uint8Array | null = null;
  let transparency: Uint8Array | null = null;
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  for (let position = 8; position + 12 <= data.length;) {
    const length = view.getUint32(position);
    const start = position + 8;
    const end = start + length;
    if (end + 4 > data.length) return null;
    const type = String.fromCharCode(...data.subarray(position + 4, position + 8));
    if (type === "IHDR" && length === 13) {
      width = view.getUint32(start);
      height = view.getUint32(start + 4);
      depth = data[start + 8]!;
      colorType = data[start + 9]!;
      if (data[start + 10] !== 0 || data[start + 11] !== 0) return null;
      interlace = data[start + 12]!;
    } else if (type === "PLTE") {
      palette = data.subarray(start, end);
    } else if (type === "tRNS") {
      transparency = data.subarray(start, end);
    } else if (type === "IDAT") {
      chunks.push(owned.subarray(start, end));
    } else if (type === "IEND") {
      break;
    }
    position = end + 4;
  }
  const channels = ({ 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 } as Record<number, number>)[colorType];
  if (!channels || ![1, 2, 4, 8, 16].includes(depth) || !imageDimensionsAllowed(width, height) || interlace > 1 || !chunks.length) return null;
  if (region && (region.sourceWidth !== width || region.sourceHeight !== height)) return null;
  if (x < 0 || y < 0 || x >= width || y >= height) return 0xff_ffff;
  if ((colorType === 2 || colorType === 4 || colorType === 6) && depth < 8) return null;
  if (colorType === 3 && (depth === 16 || !palette)) return null;
  const passes = interlace
    ? [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]]
    : [[0, 0, 1, 1]];
  let chunkIndex = 0;
  const compressed = new ReadableStream<BufferSource>({
    pull(controller) {
      const chunk = chunks[chunkIndex++];
      if (chunk) controller.enqueue(chunk);
      else controller.close();
    },
  });
  const input = new StreamBytes(compressed.pipeThrough(new DecompressionStream("deflate")), signal);
  try {
    for (const [passIndex, [startX = 0, startY = 0, stepX = 1, stepY = 1]] of passes.entries()) {
      const passWidth = Math.max(0, Math.ceil((width - startX) / stepX));
      const passHeight = Math.max(0, Math.ceil((height - startY) / stepY));
      if (!passWidth || !passHeight) continue;
      const rowBytes = Math.ceil(passWidth * channels * depth / 8);
      const firstColumn = region ? Math.max(0, Math.ceil((region.x - startX) / stepX)) : 0;
      const endColumn = region ? Math.min(passWidth, Math.ceil((region.x + region.width - startX) / stepX)) : passWidth;
      const firstRow = region ? Math.max(0, Math.ceil((region.y - startY) / stepY)) : 0;
      const endRow = region ? Math.min(passHeight, Math.ceil((region.y + region.height - startY) / stepY)) : passHeight;
      if (region && (firstColumn >= endColumn || firstRow >= endRow)) {
        if (passIndex < passes.length - 1) await input.skip((rowBytes + 1) * passHeight);
        continue;
      }
      if (!pixels && !region && (x < startX || y < startY || (x - startX) % stepX !== 0 || (y - startY) % stepY !== 0)) {
        await input.skip((rowBytes + 1) * passHeight);
        continue;
      }
      const targetX = (x - startX) / stepX;
      const targetY = region ? endRow - 1 : pixels ? passHeight - 1 : (y - startY) / stepY;
      const pixelBytes = Math.max(1, Math.ceil(channels * depth / 8));
      let previous = new Uint8Array(rowBytes);
      for (let rowIndex = 0; rowIndex <= targetY; rowIndex += 1) {
        const filter = (await input.read(1))[0]!;
        const row = await input.read(rowBytes);
        if (filter > 4) return null;
        for (let i = 0; i < row.length; i += 1) {
          const left = i >= pixelBytes ? row[i - pixelBytes]! : 0;
          const above = previous[i]!;
          const upperLeft = i >= pixelBytes ? previous[i - pixelBytes]! : 0;
          let predictor = 0;
          if (filter === 1) predictor = left;
          else if (filter === 2) predictor = above;
          else if (filter === 3) predictor = Math.floor((left + above) / 2);
          else if (filter === 4) {
            const estimate = left + above - upperLeft;
            const dl = Math.abs(estimate - left);
            const da = Math.abs(estimate - above);
            const du = Math.abs(estimate - upperLeft);
            predictor = dl <= da && dl <= du ? left : da <= du ? above : upperLeft;
          }
          row[i] = (row[i]! + predictor) & 255;
        }
        previous = row;
        if (pixels) {
          for (let column = 0; column < passWidth; column += 1) {
            const color = pngColor(row, column, channels, depth, colorType, palette, transparency, argb);
            if (color === null) return null;
            pixels[(startY + rowIndex * stepY) * width + startX + column * stepX] = color;
          }
        } else if (region) {
          const imageY = startY + rowIndex * stepY;
          if (rowIndex >= firstRow) {
            for (let column = firstColumn; column < endColumn; column += 1) {
              const color = pngColor(row, column, channels, depth, colorType, palette, transparency, true);
              if (color === null) return null;
              const imageX = startX + column * stepX;
              const offset = ((imageY - region.y) * region.width + imageX - region.x) * 4;
              region.pixels[offset] = (color >>> 16) & 0xff;
              region.pixels[offset + 1] = (color >>> 8) & 0xff;
              region.pixels[offset + 2] = color & 0xff;
              region.pixels[offset + 3] = color >>> 24;
            }
          }
        }
        if ((rowIndex & 31) === 31) await yieldDecoder(signal);
      }
      if (!pixels && !region) return pngColor(previous, targetX, channels, depth, colorType, palette, transparency, argb);
      if (region && passIndex < passes.length - 1 && endRow < passHeight) {
        await input.skip((rowBytes + 1) * (passHeight - endRow));
      }
    }
    return pixels || region ? 0 : null;
  } finally {
    await input.close();
  }
}

function pngColor(row: Uint8Array, column: number, channels: number, depth: number, colorType: number, palette: Uint8Array | null, transparency: Uint8Array | null, argb: boolean): number | null {
  const sample = (channel: number): number => {
    const bit = (column * channels + channel) * depth;
    if (depth === 16) return (row[bit >> 3]! << 8) | row[(bit >> 3) + 1]!;
    if (depth === 8) return row[bit >> 3]!;
    return (row[bit >> 3]! >> (8 - depth - (bit & 7))) & ((1 << depth) - 1);
  };
  const byte = (value: number): number => depth === 16 ? value >> 8 : value;
  let color: number;
  let alpha = 255;
  if (colorType === 3) {
    const entry = sample(0);
    const index = entry * 3;
    if (!palette || index + 2 >= palette.length) return null;
    color = palette[index]! * 0x10000 + palette[index + 1]! * 0x100 + palette[index + 2]!;
    if (argb) alpha = transparency?.[entry] ?? 255;
  } else if (colorType === 0 || colorType === 4) {
    const value = sample(0);
    const gray = depth < 8 ? Math.round(value * 255 / ((1 << depth) - 1)) : byte(value);
    color = gray * 0x10101;
    if (argb && colorType === 4) alpha = byte(sample(1));
    else if (argb && transparency && transparency.length >= 2 && value === ((transparency[0]! << 8) | transparency[1]!)) alpha = 0;
  } else {
    const red = sample(0);
    const green = sample(1);
    const blue = sample(2);
    color = byte(red) * 0x10000 + byte(green) * 0x100 + byte(blue);
    if (argb && colorType === 6) alpha = byte(sample(3));
    else if (argb && transparency && transparency.length >= 6 &&
      red === ((transparency[0]! << 8) | transparency[1]!) &&
      green === ((transparency[2]! << 8) | transparency[3]!) &&
      blue === ((transparency[4]! << 8) | transparency[5]!)) alpha = 0;
  }
  return (argb ? alpha * 0x1000000 : 0) + color;
}
