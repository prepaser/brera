import { decodePacket } from "./protocol.js";
import type { RuntimeValue } from "./protocol.js";
import {
  asyncTaskStateBytes,
  type AsyncTaskState,
} from "./runtime-async.js";

export const MAX_ASYNC_HANDLE = 0xffff_ffff;
export const MAX_RETAINED_ASYNC_TASKS = 65_536;
export const MAX_RETAINED_ASYNC_TASK_BYTES = 8 * 1024 * 1024;
export const RUNTIME_SNAPSHOT_KIND = "brera-runtime-snapshot";
export const RUNTIME_SNAPSHOT_VERSION = 1;
const MAX_INPUT_TIMEOUT_MS = 0xffff_ffff;

export interface RuntimeSnapshotTask extends AsyncTaskState {
  handle: number;
}

export interface RuntimeSnapshotAsync {
  nextHandle: number;
  tasks: RuntimeSnapshotTask[];
}

export interface RuntimeSnapshotEnvelope {
  kind: typeof RUNTIME_SNAPSHOT_KIND;
  version: typeof RUNTIME_SNAPSHOT_VERSION;
  runtime: Uint8Array;
  inputTimeoutRemaining: number | null;
  timePoint: bigint;
  async: RuntimeSnapshotAsync;
}

export function decodeRuntimeSnapshot(data: Uint8Array): {
  runtime: Uint8Array;
  async: RuntimeSnapshotAsync;
  inputTimeoutRemaining: number | null;
  timePoint: bigint | null;
} {
  let value: unknown;
  try {
    value = decodePacket<unknown>(data);
  } catch (error) {
    throw new Error("invalid runtime snapshot envelope", { cause: error });
  }
  if (
    !isRecord(value) || value.kind !== RUNTIME_SNAPSHOT_KIND ||
    value.version !== RUNTIME_SNAPSHOT_VERSION ||
    !(value.runtime instanceof Uint8Array) || !isAsyncSnapshot(value.async) ||
    (value.timePoint !== undefined && (typeof value.timePoint !== "bigint" ||
      value.timePoint < -(1n << 63n) || value.timePoint > (1n << 63n) - 1n)) ||
    (value.inputTimeoutRemaining !== null &&
      (typeof value.inputTimeoutRemaining !== "number" ||
        !Number.isFinite(value.inputTimeoutRemaining) ||
        value.inputTimeoutRemaining < 0 ||
        value.inputTimeoutRemaining > MAX_INPUT_TIMEOUT_MS))
  ) throw new Error("invalid runtime snapshot envelope");
  return {
    runtime: value.runtime,
    async: value.async,
    inputTimeoutRemaining: value.inputTimeoutRemaining as number | null,
    timePoint: value.timePoint === undefined ? null : value.timePoint as bigint,
  };
}

export function isAsyncSnapshot(value: unknown): value is RuntimeSnapshotAsync {
  if (
    !isRecord(value) ||
    !isAsyncNextHandle(value.nextHandle) ||
    !Array.isArray(value.tasks) ||
    value.tasks.length > MAX_RETAINED_ASYNC_TASKS
  ) {
    return false;
  }
  const nextHandle = value.nextHandle;
  const handles = new Set<number>();
  let bytes = 0;
  return value.tasks.every((task) => {
    if (!isRecord(task) || !isAsyncHandle(task.handle) || handles.has(task.handle)) {
      return false;
    }
    handles.add(task.handle);
    if (!isAsyncSnapshotTask(task) || task.handle >= nextHandle) return false;
    bytes += asyncTaskStateBytes(task.handle, task as unknown as RuntimeSnapshotTask);
    return bytes <= MAX_RETAINED_ASYNC_TASK_BYTES;
  });
}

function isAsyncHandle(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= 1 &&
    value <= MAX_ASYNC_HANDLE
  );
}

function isAsyncNextHandle(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= 1 &&
    value <= MAX_ASYNC_HANDLE + 1
  );
}

function isAsyncSnapshotTask(value: Record<string, unknown>): boolean {
  if (value.status === 2) return isRuntimeValue(value.value) && value.error === null;
  if (value.status === 3) return value.value === null && typeof value.error === "string";
  return value.status === 4 && value.value === null && value.error === null;
}

function isRuntimeValue(value: unknown): value is RuntimeValue {
  if (!isRecord(value)) return false;
  if (value.type === "empty") return true;
  if (value.type === "int") {
    return typeof value.value === "bigint" || Number.isSafeInteger(value.value);
  }
  return value.type === "string" && typeof value.value === "string";
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
