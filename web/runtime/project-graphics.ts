import { graphicsDimensionsAllowed } from "./project-media.js";
import type { ImageArgbRegion } from "./project-image-map.js";

export interface GraphicsFont {
  name: string;
  size: number;
  style: number;
}

export function dashPattern(style: number, width: number): number[] {
  switch (style) {
    case 0:
      return [];
    case 1:
      return [3 * width, width];
    case 2:
      return [width, width];
    case 3:
      return [3 * width, width, width, width];
    case 4:
      return [3 * width, width, width, width, width, width];
    default:
      throw new Error(`GDASHSTYLE style out of range: ${style}`);
  }
}

export function graphicsId(value: number): number {
  if (value < 0 || value > 0x7fff_ffff) {
    throw new Error(`graphics ID out of range: ${value}`);
  }
  return value;
}

export function graphicsSavePath(fileNumber: number, requestedPath: string): string | null {
  if (!Number.isInteger(fileNumber) || fileNumber < 0 || fileNumber > 0x7fff_ffff) return null;
  const name = `img${fileNumber.toString().padStart(4, "0")}.png`;
  return requestedPath === name || requestedPath === `sav/${name}` ? requestedPath : null;
}

export function colorArgb(value: number): number {
  if (value < 0 || value > 0xffff_ffff) {
    throw new Error(`ARGB color out of range: ${value}`);
  }
  return value;
}

export function point(values: readonly number[], offset: number): readonly [number, number] {
  const x = graphicsInt32(values[offset] ?? 0, offset + 1);
  const y = graphicsInt32(values[offset + 1] ?? 0, offset + 2);
  return [x, y];
}

export function rectangle(values: readonly number[], offset: number): readonly [number, number, number, number] {
  const [x, y] = point(values, offset);
  const width = graphicsInt32(values[offset + 2] ?? 0, offset + 3);
  const height = graphicsInt32(values[offset + 3] ?? 0, offset + 4);
  if (width === 0 || height === 0) throw new Error("graphics rectangle cannot be empty");
  return [x, y, width, height];
}

export function graphicsInt32(value: number, argument: number): number {
  if (value < -0x8000_0000 || value > 0x7fff_ffff) {
    throw new Error(`graphics argument ${argument} out of range: ${value}`);
  }
  return value;
}

export function cbgDepth(value: number, argument: number): number {
  const depth = graphicsInt32(value, argument);
  if (depth === 0) throw new Error(`CBG argument ${argument} cannot be zero`);
  return depth;
}

export function graphicsFontSize(value: number): number {
  if (!Number.isInteger(value) || value <= 0 || value > 1_000_000) {
    throw new Error(`graphics font size out of range: ${value}`);
  }
  return value;
}

export function graphicsFontStyle(value: number | bigint): number {
  if (typeof value === "bigint") return Number(BigInt.asUintN(4, value));
  if (!Number.isSafeInteger(value)) {
    throw new Error(`graphics font style out of range: ${value}`);
  }
  return Number(BigInt.asUintN(4, BigInt(value)));
}

export function graphicsCanvasFont(font: GraphicsFont): string {
  const italic = font.style & 2 ? "italic" : "normal";
  const weight = font.style & 1 ? "700" : "400";
  return `${italic} ${weight} ${font.size}px ${JSON.stringify(font.name)}`;
}

export function blendBlueMask(
  destination: Uint8ClampedArray,
  source: Uint8ClampedArray,
  mask: Uint8ClampedArray,
): void {
  for (let offset = 0; offset < destination.length; offset += 4) {
    const blue = mask[offset + 2] ?? 0;
    if (blue === 0) continue;
    if (blue === 255) {
      destination[offset] = source[offset]!;
      destination[offset + 1] = source[offset + 1]!;
      destination[offset + 2] = source[offset + 2]!;
      destination[offset + 3] = source[offset + 3]!;
      continue;
    }
    const weight = blue + 1;
    for (let channel = 0; channel < 4; channel += 1) {
      destination[offset + channel] =
        ((source[offset + channel] ?? 0) * weight +
          (destination[offset + channel] ?? 0) * (256 - weight)) >>
        8;
    }
  }
}

export function isIdentityColorMatrix(matrix: readonly number[]): boolean {
  for (let row = 0; row < 5; row += 1) {
    for (let column = 0; column < 4; column += 1) {
      if ((matrix[row * 5 + column] ?? 0) !== (row === column ? 256 : 0)) return false;
    }
  }
  return true;
}

export async function yieldGraphics(signal?: AbortSignal): Promise<void> {
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
  signal?.throwIfAborted();
}

export function pixelColor(context: OffscreenCanvasRenderingContext2D, x: number, y: number): number {
  const [red = 0, green = 0, blue = 0, alpha = 0] = context.getImageData(x, y, 1, 1).data;
  return (alpha * 0x1000000 + red * 0x10000 + green * 0x100 + blue) >>> 0;
}

export interface TransformedRegion {
  readonly kind: "region";
  readonly canvas: OffscreenCanvas;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly rawX: number;
  readonly rawY: number;
  readonly rawWidth: number;
  readonly rawHeight: number;
}

export interface EmptyTransformedRegion {
  readonly kind: "empty";
}

export async function transformedGraphicsRegion(
  source: OffscreenCanvas | ImageBitmap,
  sourceX: number,
  sourceY: number,
  sourceWidth: number,
  sourceHeight: number,
  matrix: readonly number[],
  current: () => boolean,
  signal?: AbortSignal,
  rawRegion?: ImageArgbRegion | null,
): Promise<TransformedRegion | EmptyTransformedRegion | null> {
  const rawWidth = Math.abs(sourceWidth);
  const rawHeight = Math.abs(sourceHeight);
  const rawX = Math.min(sourceX, sourceX + sourceWidth);
  const rawY = Math.min(sourceY, sourceY + sourceHeight);
  const x = Math.max(0, rawX);
  const y = Math.max(0, rawY);
  const width = Math.min(source.width, rawX + rawWidth) - x;
  const height = Math.min(source.height, rawY + rawHeight) - y;
  if (width <= 0 || height <= 0) return { kind: "empty" };
  if (!graphicsDimensionsAllowed(width, height)) return null;
  if (width * height <= 262_144) return transformedRegion(source, sourceX, sourceY, sourceWidth, sourceHeight, matrix, rawRegion);
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d");
  if (!context) return null;
  const raw = rawRegion && rawRegion.sourceWidth === source.width && rawRegion.sourceHeight === source.height &&
    rawRegion.x === x && rawRegion.y === y && rawRegion.width === width && rawRegion.height === height ? rawRegion : null;
  const rows = Math.max(1, Math.floor(131_072 / width));
  for (let top = 0; top < height; top += rows) {
    const count = Math.min(rows, height - top);
    context.drawImage(source, x, y + top, width, count, 0, top, width, count);
    const image = context.getImageData(0, top, width, count);
    if (raw) {
      const first = top * width;
      for (let index = 0; index < width * count; index += 1) {
        const sourceIndex = first + index;
        if (raw.known && !(raw.known[sourceIndex >> 3]! & 1 << (sourceIndex & 7))) continue;
        const from = sourceIndex * 4;
        const to = index * 4;
        image.data[to] = raw.pixels[from]!;
        image.data[to + 1] = raw.pixels[from + 1]!;
        image.data[to + 2] = raw.pixels[from + 2]!;
        image.data[to + 3] = raw.pixels[from + 3]!;
      }
    }
    applyColorMatrix(image.data, matrix);
    context.putImageData(image, 0, top);
    await yieldGraphics(signal);
    if (!current()) return null;
  }
  return { kind: "region", canvas, x, y, width, height, rawX, rawY, rawWidth, rawHeight };
}

export function transformedRegion(
  source: OffscreenCanvas | ImageBitmap,
  sourceX: number,
  sourceY: number,
  sourceWidth: number,
  sourceHeight: number,
  matrix: readonly number[],
  rawRegion?: ImageArgbRegion | null,
): TransformedRegion | EmptyTransformedRegion | null {
  const rawWidth = Math.abs(sourceWidth);
  const rawHeight = Math.abs(sourceHeight);
  const rawX = Math.min(sourceX, sourceX + sourceWidth);
  const rawY = Math.min(sourceY, sourceY + sourceHeight);
  const x = Math.max(0, rawX);
  const y = Math.max(0, rawY);
  const right = Math.min(source.width, rawX + rawWidth);
  const bottom = Math.min(source.height, rawY + rawHeight);
  const width = right - x;
  const height = bottom - y;
  if (width <= 0 || height <= 0) return { kind: "empty" };
  if (!graphicsDimensionsAllowed(width, height)) return null;
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d");
  if (!context) return null;
  let image: ImageData;
  if (rawRegion && rawRegion.sourceWidth === source.width && rawRegion.sourceHeight === source.height &&
      rawRegion.x === x && rawRegion.y === y && rawRegion.width === width && rawRegion.height === height) {
    if (rawRegion.known) {
      context.drawImage(source, x, y, width, height, 0, 0, width, height);
      image = context.getImageData(0, 0, width, height);
      for (let index = 0; index < width * height; index += 1) {
        if (!(rawRegion.known[index >> 3]! & 1 << (index & 7))) continue;
        const offset = index * 4;
        image.data[offset] = rawRegion.pixels[offset]!;
        image.data[offset + 1] = rawRegion.pixels[offset + 1]!;
        image.data[offset + 2] = rawRegion.pixels[offset + 2]!;
        image.data[offset + 3] = rawRegion.pixels[offset + 3]!;
      }
    } else {
      image = new ImageData(rawRegion.pixels, width, height);
    }
  } else {
    context.drawImage(source, x, y, width, height, 0, 0, width, height);
    image = context.getImageData(0, 0, width, height);
  }
  applyColorMatrix(image.data, matrix);
  context.putImageData(image, 0, 0);
  return { kind: "region", canvas, x, y, width, height, rawX, rawY, rawWidth, rawHeight };
}

export function transformedDestination(
  region: TransformedRegion,
  x: number,
  y: number,
  width: number,
  height: number,
): readonly [number, number, number, number] {
  const destinationX = Math.min(x, x + width);
  const destinationY = Math.min(y, y + height);
  const destinationWidth = Math.abs(width);
  const destinationHeight = Math.abs(height);
  return [
    destinationX + ((region.x - region.rawX) * destinationWidth) / region.rawWidth,
    destinationY + ((region.y - region.rawY) * destinationHeight) / region.rawHeight,
    (region.width * destinationWidth) / region.rawWidth,
    (region.height * destinationHeight) / region.rawHeight,
  ];
}

export function applyColorMatrix(pixels: Uint8ClampedArray, raw: readonly number[]): void {
  for (let offset = 0; offset < pixels.length; offset += 4) {
    const red = pixels[offset] ?? 0;
    const green = pixels[offset + 1] ?? 0;
    const blue = pixels[offset + 2] ?? 0;
    const alpha = pixels[offset + 3] ?? 0;
    pixels[offset] = matrixChannel(raw, red, green, blue, alpha, 0);
    pixels[offset + 1] = matrixChannel(raw, red, green, blue, alpha, 1);
    pixels[offset + 2] = matrixChannel(raw, red, green, blue, alpha, 2);
    pixels[offset + 3] = matrixChannel(raw, red, green, blue, alpha, 3);
  }
}

function matrixChannel(matrix: readonly number[], red: number, green: number, blue: number, alpha: number, channel: number): number {
  const value = red * (matrix[channel] ?? 0) + green * (matrix[channel + 5] ?? 0) + blue * (matrix[channel + 10] ?? 0) + alpha * (matrix[channel + 15] ?? 0) + 255 * (matrix[channel + 20] ?? 0);
  return Math.min(255, Math.max(0, Math.round(value / 256)));
}

export function argb(value: number): string {
  const color = value >>> 0;
  const alpha = ((color >>> 24) & 0xff) / 255;
  const red = (color >>> 16) & 0xff;
  const green = (color >>> 8) & 0xff;
  const blue = color & 0xff;
  return `rgba(${red}, ${green}, ${blue}, ${alpha})`;
}
