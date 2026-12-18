export interface ConsoleImageFramePlacement {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export function consoleImageFramePlacement(
  sourceWidth: number,
  sourceHeight: number,
  frameX: number,
  frameY: number,
  frameWidth: number,
  frameHeight: number,
  width: number,
  height: number,
  flipX: boolean,
  flipY: boolean,
): ConsoleImageFramePlacement {
  const x = (frameX * width) / Math.max(1, sourceWidth);
  const y = (frameY * height) / Math.max(1, sourceHeight);
  const scaledWidth = (frameWidth * width) / Math.max(1, sourceWidth);
  const scaledHeight = (frameHeight * height) / Math.max(1, sourceHeight);
  return {
    x: flipX ? width - x - scaledWidth : x,
    y: flipY ? height - y - scaledHeight : y,
    width: scaledWidth,
    height: scaledHeight,
  };
}
