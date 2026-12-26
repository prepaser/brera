import type { ConsoleSnapshot } from "./console-model.js";
import { foldPath, normalizePath } from "./provider-paths.js";
import { decodePacket, encodePacketChunks } from "./protocol.js";
import { schedulerYield } from "./runtime-helpers.js";

export const MAX_QUICK_SAVE_BYTES = 64 * 1024 * 1024;
const QUICK_SCOPE_PATTERN = /^[a-f0-9]{64}$/;
const MAX_QUICK_MEMORY_OVERLAY_ENTRIES = 20_000;
const MAX_QUICK_MEMORY_OVERLAY_BYTES = 64 * 1024 * 1024;
const textEncoder = new TextEncoder();

export interface QuickContinuation {
  kind: "brera-quick-continuation";
  version: 1;
  runtime: Uint8Array;
  console: ConsoleSnapshot;
  fingerprint?: string;
  scope: string;
  memoryOverlay: QuickMemoryOverlay;
  prompt?: QuickPrompt;
}

export interface QuickPrompt {
  readonly value: string;
  readonly position: readonly [number, number, number] | null;
}

function isPrompt(prompt: QuickPrompt): boolean {
  return typeof prompt?.value === "string" && (prompt.position === null ||
    (Array.isArray(prompt.position) && prompt.position.length === 3 && prompt.position.every(Number.isSafeInteger)));
}

export interface QuickMemoryOverlay {
  readonly files: readonly QuickMemoryOverlayFile[];
  readonly deleted: readonly string[];
}

export interface QuickMemoryOverlayFile {
  readonly key: string;
  readonly path: string;
  readonly data: Uint8Array;
}

export async function encodeQuickContinuation(
  runtime: Uint8Array,
  console: ConsoleSnapshot,
  scope: string,
  fingerprint?: string,
  memoryOverlay: QuickMemoryOverlay = { files: [], deleted: [] },
  prompt?: QuickPrompt,
  signal?: AbortSignal,
  stableBuffers?: ReadonlySet<ArrayBufferLike>,
): Promise<Uint8Array> {
  signal?.throwIfAborted();
  if (!scope || !QUICK_SCOPE_PATTERN.test(scope)) throw new Error("invalid quick continuation scope");
  if (!isMemoryOverlay(memoryOverlay)) throw new Error("invalid quick memory overlay");
  let remaining = MAX_QUICK_SAVE_BYTES - runtime.byteLength;
  for (const file of memoryOverlay.files) remaining -= file.data.byteLength;
  if (remaining <= 0) throw new Error(`quick save exceeds ${MAX_QUICK_SAVE_BYTES} bytes`);
  const continuation = {
    kind: "brera-quick-continuation",
    version: 1,
    runtime,
    console,
    ...(fingerprint ? { fingerprint } : {}),
    scope,
    memoryOverlay,
    ...(prompt && { prompt }),
  } satisfies QuickContinuation;
  const chunks: Uint8Array[] = [];
  let length = 0;
  for await (const chunk of encodePacketChunks(continuation, signal, { snapshot: false })) {
    length += chunk.byteLength;
    if (length > MAX_QUICK_SAVE_BYTES) throw new Error(`quick save exceeds ${MAX_QUICK_SAVE_BYTES} bytes`);
    // Scratch is reused; stable buffers must remain unchanged until encoding completes.
    chunks.push(stableBuffers?.has(chunk.buffer) ? chunk : chunk.slice());
  }
  const data = new Uint8Array(length);
  let offset = 0;
  let deadline = performance.now() + 8;
  for (const chunk of chunks) {
    signal?.throwIfAborted();
    data.set(chunk, offset);
    offset += chunk.byteLength;
    if (performance.now() >= deadline) {
      await schedulerYield();
      deadline = performance.now() + 8;
    }
  }
  signal?.throwIfAborted();
  return data;
}

export function decodeQuickContinuation(data: Uint8Array): QuickContinuation {
  const continuation = decodeQuickContinuationView(data);
  return { ...continuation, memoryOverlay: copyMemoryOverlay(continuation.memoryOverlay) };
}

export function decodeQuickContinuationView(data: Uint8Array): QuickContinuation {
  assertQuickContinuationSize(data);
  let value: Partial<QuickContinuation>;
  try {
    value = decodePacket<Partial<QuickContinuation>>(data);
  } catch (error) {
    throw new Error("invalid quick continuation", { cause: error });
  }
  if (
    !value || typeof value !== "object" || Array.isArray(value) ||
    value.kind !== "brera-quick-continuation" || value.version !== 1 ||
    !(value.runtime instanceof Uint8Array) || value.console?.version !== 1 ||
    (value.fingerprint !== undefined && typeof value.fingerprint !== "string") ||
    (value.prompt !== undefined && !isPrompt(value.prompt)) ||
    typeof value.scope !== "string" || !QUICK_SCOPE_PATTERN.test(value.scope) ||
    !isMemoryOverlay(value.memoryOverlay)
  ) throw new Error("invalid quick continuation");
  return value as QuickContinuation;
}

function isMemoryOverlay(value: unknown): value is QuickMemoryOverlay {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const overlay = value as Partial<QuickMemoryOverlay>;
  if (!Array.isArray(overlay.files) || !Array.isArray(overlay.deleted)) return false;
  if (overlay.files.length + overlay.deleted.length > MAX_QUICK_MEMORY_OVERLAY_ENTRIES) return false;
  const keys = new Set<string>();
  const canonicalKeys = new Set<string>();
  let bytes = 0;
  for (const file of overlay.files) {
    if (!file || typeof file !== "object" || Array.isArray(file)) return false;
    const candidate = file as Partial<QuickMemoryOverlayFile>;
    if (
      typeof candidate.key !== "string" ||
      typeof candidate.path !== "string" ||
      !(candidate.data instanceof Uint8Array) ||
      !isOverlayFileKey(candidate.key, candidate.path) ||
      keys.has(candidate.key) ||
      canonicalKeys.has(foldPath(candidate.path))
    )
      return false;
    keys.add(candidate.key);
    canonicalKeys.add(foldPath(candidate.path));
    bytes += candidate.data.byteLength + overlayStringBytes(candidate.key) + overlayStringBytes(candidate.path);
    if (bytes > MAX_QUICK_MEMORY_OVERLAY_BYTES) return false;
  }
  for (const key of overlay.deleted) {
    if (typeof key !== "string" || !isOverlayKey(key) || keys.has(key) || canonicalKeys.has(foldPath(key))) return false;
    keys.add(key);
    canonicalKeys.add(foldPath(key));
    bytes += overlayStringBytes(key);
    if (bytes > MAX_QUICK_MEMORY_OVERLAY_BYTES) return false;
  }
  return true;
}

function copyMemoryOverlay(overlay: QuickMemoryOverlay): QuickMemoryOverlay {
  return {
    files: overlay.files.map(({ key, path, data }) => ({ key, path, data: data.slice() })),
    deleted: [...overlay.deleted],
  };
}

function isOverlayFileKey(key: string, path: string): boolean {
  try {
    return path === normalizePath(path) && key === foldPath(path);
  } catch {
    return false;
  }
}

function isOverlayKey(key: string): boolean {
  try {
    return key === normalizePath(key) && key === foldPath(key);
  } catch {
    return false;
  }
}

function overlayStringBytes(value: string): number {
  return textEncoder.encode(value).byteLength;
}

export function assertQuickContinuationSize(data: Uint8Array): void {
  if (data.byteLength > MAX_QUICK_SAVE_BYTES) {
    throw new Error(`quick save exceeds ${MAX_QUICK_SAVE_BYTES} bytes`);
  }
}
