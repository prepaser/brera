import { MAX_QUICK_SAVE_BYTES } from "./continuation.js";
import { normalizePath } from "./provider-paths.js";

const DEFAULT_FILE_BYTES = 16 * 1024 * 1024;
export const MAX_SAVE_FILE_BYTES = 256 * 1024 * 1024;

export function quickSavePath(scope: string): string {
  if (scope && !/^[a-f0-9]{64}$/.test(scope)) throw new Error("invalid quick save project scope");
  return scope ? `sav/brera_quick_${scope}.brq` : "sav/brera_quick.brq";
}

export function fileReadLimit(path: string): number {
  const normalized = savePath(path);
  if (isQuickSavePath(normalized)) return MAX_QUICK_SAVE_BYTES;
  return /\.(?:sav|dat)$/i.test(normalized) ? MAX_SAVE_FILE_BYTES : DEFAULT_FILE_BYTES;
}

export function assertFileWriteSize(path: string, data: Uint8Array): void {
  if (data.byteLength > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
}

export function isQuickSavePath(path: string): boolean {
  return /(?:^|\/)brera_quick(?:_[a-f0-9]{64})?\.brq$/i.test(path);
}

function savePath(path: string): string {
  return normalizePath(path).replace(/\.brera-[^/]+\.tmp(?:\.previous)?$/i, "");
}

export const ROOT_SAVE = /^(?:save[0-9]+\.sav|global\.sav|txt[0-9]+\.txt)$/i;
export const DATA_SAVE = /^(?:chara|var)_[^/]+\.dat$/i;

export function isGameSave(path: string): boolean {
  return ROOT_SAVE.test(path) || (/^dat\//i.test(path) && DATA_SAVE.test(path.slice(4))) ||
    (/^sav\//i.test(path) && !isQuickSavePath(path));
}
