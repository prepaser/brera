import { digestHex } from "./sha256.js";

export async function digestRevision(entries: readonly string[]): Promise<string> {
  return digestBytes(new TextEncoder().encode(entries.join("\n")));
}

export async function digestBytes(data: Uint8Array): Promise<string> {
  const input = data.buffer instanceof ArrayBuffer
    ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    : Uint8Array.from(data);
  const hash = new Uint8Array(
    await crypto.subtle.digest("SHA-256", input),
  );
  return digestHex(hash);
}

export function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index++) if (left[index] !== right[index]) return false;
  return true;
}
