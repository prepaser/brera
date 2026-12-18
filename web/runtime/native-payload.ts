import { schedulerYield } from "./runtime-helpers.js";

export function encodeBase64(data: Uint8Array): string {
  let value = "";
  for (let offset = 0; offset < data.length; offset += 0x8000) {
    value += String.fromCharCode(...data.subarray(offset, offset + 0x8000));
  }
  return btoa(value);
}

export async function encodeNativePayload(data: Uint8Array, signal?: AbortSignal): Promise<string> {
  const encode = (data as Uint8Array & { toBase64?: () => string }).toBase64;
  const chunkBytes = encode ? 3 * 512 * 1024 : 3 * 8192;
  const parts: string[] = [];
  let deadline = performance.now() + 8;
  for (let offset = 0; offset < data.length; offset += chunkBytes) {
    signal?.throwIfAborted();
    const chunk = data.subarray(offset, offset + chunkBytes);
    parts.push(encode ? encode.call(chunk) : encodeBase64(chunk));
    if (offset + chunkBytes < data.length && performance.now() >= deadline) {
      await schedulerYield();
      deadline = performance.now() + 8;
    }
  }
  return parts.join("");
}

export async function decodeNativePayload(value: string, limit: number, label: string, signal?: AbortSignal): Promise<Uint8Array<ArrayBuffer>> {
  if (value.length % 4 !== 0) throw new Error(`invalid native ${label}`);
  const padding = value.endsWith("==") ? 2 : value.endsWith("=") ? 1 : 0;
  const size = value.length / 4 * 3 - padding;
  if (size > limit) throw new Error(`${label} exceeds ${limit} bytes`);
  const data = new Uint8Array(size);
  const decode = (data as Uint8Array & { setFromBase64?: (chunk: string) => { read: number; written: number } }).setFromBase64;
  const chunkSize = decode ? 1024 * 1024 : 64 * 1024;
  let written = 0;
  let deadline = performance.now() + 8;
  try {
    for (let offset = 0; offset < value.length; offset += chunkSize) {
      signal?.throwIfAborted();
      const chunk = value.slice(offset, offset + chunkSize);
      if (decode) {
        const result = decode.call(data.subarray(written), chunk);
        if (result.read !== chunk.length) throw new Error(`incomplete native ${label}`);
        written += result.written;
      } else {
        const binary = atob(chunk);
        for (let index = 0; index < binary.length; index += 1) data[written++] = binary.charCodeAt(index);
      }
      if (offset + chunkSize < value.length && performance.now() >= deadline) {
        await schedulerYield();
        deadline = performance.now() + 8;
      }
    }
  } catch (error) {
    signal?.throwIfAborted();
    throw new Error(`invalid native ${label}`, { cause: error });
  }
  if (written !== size) throw new Error(`invalid native ${label}`);
  return data;
}
