const MAX_IMAGE_DIMENSION = 8192;
const MAX_IMAGE_PIXELS = MAX_IMAGE_DIMENSION * MAX_IMAGE_DIMENSION;
const MAX_GRAPHICS_DIMENSION = 4096;
export const MAX_GRAPHICS_PIXELS = MAX_GRAPHICS_DIMENSION * MAX_GRAPHICS_DIMENSION;
const PNG_IMAGE_METADATA = new Set(["eXIf", "iCCP", "gAMA", "cHRM", "sRGB", "cICP", "mDCv", "cLLi"]);

export function imageDecodeBytes(data: Uint8Array): Uint8Array {
  if (data.length < 8 || ![137, 80, 78, 71, 13, 10, 26, 10].every((byte, index) => data[index] === byte)) return data;
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const parts: Uint8Array[] = [data.subarray(0, 8)];
  let length = 8;
  let changed = false;
  for (let offset = 8; offset < data.length;) {
    if (offset + 12 > data.length) return data;
    const end = offset + view.getUint32(offset) + 12;
    if (end > data.length) return data;
    const type = String.fromCharCode(...data.subarray(offset + 4, offset + 8));
    if (PNG_IMAGE_METADATA.has(type)) changed = true;
    else {
      parts.push(data.subarray(offset, end));
      length += end - offset;
    }
    offset = end;
    if (type === "IEND") {
      parts.push(data.subarray(offset));
      length += data.length - offset;
      break;
    }
  }
  if (!changed) return data;
  const result = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
}

export function imageMime(path: string): string {
  const extension = path.split(".").pop()?.toLowerCase();
  return (
    {
      bmp: "image/bmp",
      gif: "image/gif",
      jpeg: "image/jpeg",
      jpg: "image/jpeg",
      png: "image/png",
      svg: "image/svg+xml",
      webp: "image/webp",
    }[extension ?? ""] ?? "application/octet-stream"
  );
}

export function imageDimensionsAllowed(width: number, height: number): boolean {
  return (
    Number.isSafeInteger(width) &&
    Number.isSafeInteger(height) &&
    width > 0 &&
    height > 0 &&
    width <= MAX_IMAGE_DIMENSION &&
    height <= MAX_IMAGE_DIMENSION &&
    width * height <= MAX_IMAGE_PIXELS
  );
}

export function graphicsDimensionsAllowed(width: number, height: number): boolean {
  return (
    Number.isSafeInteger(width) &&
    Number.isSafeInteger(height) &&
    width > 0 &&
    height > 0 &&
    width <= MAX_GRAPHICS_DIMENSION &&
    height <= MAX_GRAPHICS_DIMENSION &&
    width * height <= MAX_GRAPHICS_PIXELS
  );
}
