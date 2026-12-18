import { graphicsDimensionsAllowed, imageDimensionsAllowed } from "./project-media.js";

const MAX_ANIMATION_DELAY = 0x7fff_ffff;

export interface SpriteFrameMetadata {
  path: string;
  sourceGeneration?: number;
  sourceWidth: number;
  sourceHeight: number;
  cropX: number;
  cropY: number;
  cropWidth: number;
  cropHeight: number;
  width: number;
  height: number;
  x: number;
  y: number;
  delay: number;
  empty?: boolean;
}

export function clipSpriteFrame(
  frame: SpriteFrameMetadata,
  canvasWidth: number,
  canvasHeight: number,
): SpriteFrameMetadata {
  const left = Math.max(0, frame.x);
  const top = Math.max(0, frame.y);
  const right = Math.min(canvasWidth, frame.x + frame.cropWidth);
  const bottom = Math.min(canvasHeight, frame.y + frame.cropHeight);
  const width = right - left;
  const height = bottom - top;
  if (width <= 0 || height <= 0) {
    return { ...frame, cropWidth: 0, cropHeight: 0, width: 0, height: 0, empty: true };
  }
  return {
    ...frame,
    cropWidth: width,
    cropHeight: height,
    width,
    height,
    x: left,
    y: top,
  };
}

export function animationState<T extends { delay: number }>(sprite: {
  frames: readonly T[];
  animationStart: number | null;
}, now = performance.now()): { index: number; remaining: number } | null {
  if (!sprite.frames.length) return null;
  if (sprite.animationStart === null) sprite.animationStart = now;
  const duration = sprite.frames.reduce((sum, frame) => sum + frame.delay, 0);
  if (!Number.isFinite(duration) || duration <= 0) return null;
  let elapsed = (now - sprite.animationStart) % duration;
  for (let index = 0; index < sprite.frames.length; index += 1) {
    const delay = sprite.frames[index]!.delay;
    if (elapsed < delay) return { index, remaining: Math.max(1, Math.ceil(delay - elapsed)) };
    elapsed -= delay;
  }
  return null;
}

export function currentFrame<T extends { delay: number }>(sprite: {
  frames: readonly T[];
  animationStart: number | null;
}): T | null {
  const state = animationState(sprite);
  return state ? sprite.frames[state.index] ?? null : null;
}

export function nextFrameDelay<T extends { delay: number }>(sprite: {
  frames: readonly T[];
  animationStart: number | null;
}): number | null {
  return animationState(sprite)?.remaining ?? null;
}

export function isResourcePath(path: string): boolean {
  const normalized = path.toLowerCase();
  return normalized === "resources" || normalized.startsWith("resources/");
}

export function parseSpriteInteger(value: string): number | null {
  const normalized = value.trim();
  if (!/^[+-]?\d+$/.test(normalized)) return null;
  const parsed = Number(normalized);
  return Number.isInteger(parsed) && parsed >= -0x8000_0000 && parsed <= 0x7fff_ffff
    ? parsed
    : null;
}

export function spriteFrameMetadata(
  values: readonly string[],
  imageWidth: number,
  imageHeight: number,
  path: string,
): SpriteFrameMetadata | null {
  if (!imageDimensionsAllowed(imageWidth, imageHeight)) return null;
  let cropX = 0;
  let cropY = 0;
  let x = 0;
  let y = 0;
  let cropWidth = imageWidth;
  let cropHeight = imageHeight;
  let width = cropWidth;
  let height = cropHeight;
  if (values.length < 6) {
    if (!graphicsDimensionsAllowed(cropWidth, cropHeight) || !graphicsDimensionsAllowed(width, height)) return null;
    return { path, sourceWidth: imageWidth, sourceHeight: imageHeight, cropX, cropY, cropWidth, cropHeight, width, height, x, y, delay: 1000 };
  }
  const allIntegers = (items: readonly (number | null)[]): items is number[] =>
    items.every((value) => value !== null);
  const region = values.slice(2, 6).map(parseSpriteInteger);
  if (allIntegers(region)) {
    const [regionX = 0, regionY = 0, regionWidth = imageWidth, regionHeight = imageHeight] = region;
    if (!graphicsDimensionsAllowed(regionWidth, regionHeight) || regionX >= imageWidth || regionY >= imageHeight || regionX + regionWidth <= 0 || regionY + regionHeight <= 0) return null;
    cropX = regionX;
    cropY = regionY;
    cropWidth = regionWidth;
    cropHeight = regionHeight;
    width = cropWidth;
    height = cropHeight;
  }
  if (values.length >= 8) {
    const position = values.slice(6, 8).map(parseSpriteInteger);
    if (allIntegers(position)) {
      x = position[0] ?? 0;
      y = position[1] ?? 0;
    }
  }
  let delay = 1000;
  if (values.length >= 9) {
    const parsedDelay = parseSpriteInteger(values[8] ?? "");
    if (parsedDelay === null) {
      delay = 1;
    } else if (parsedDelay <= 0) {
      return null;
    } else {
      delay = Math.min(parsedDelay, MAX_ANIMATION_DELAY);
    }
  }
  if (values.length >= 11) {
    const destination = values.slice(9, 11).map(parseSpriteInteger);
    if (allIntegers(destination)) {
      width = Math.abs(destination[0] ?? width);
      height = Math.abs(destination[1] ?? height);
      if (!graphicsDimensionsAllowed(width, height)) return null;
    }
  }
  if (!graphicsDimensionsAllowed(cropWidth, cropHeight) || !graphicsDimensionsAllowed(width, height)) return null;
  return { path, sourceWidth: imageWidth, sourceHeight: imageHeight, cropX, cropY, cropWidth, cropHeight, width, height, x, y, delay };
}
