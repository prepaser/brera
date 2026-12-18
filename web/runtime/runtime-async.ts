import { encodePacket } from "./protocol.js";
import type { RuntimeValue } from "./protocol.js";
import type { AsyncTaskHandle, AsyncTaskResult } from "./async-pool.js";

export interface AsyncTaskState {
  status: number;
  value: RuntimeValue | null;
  error: string | null;
}

export interface ManagedAsyncTask extends AsyncTaskState {
  readonly task: AsyncTaskHandle;
  readonly waiters: Set<() => void>;
  readonly reservedBytes: number;
}

export function asyncResultLimitTask(): AsyncTaskState {
  return {
    status: 3,
    value: null,
    error: "[E_ASYNC_RESULT_LIMIT] retained async result exceeds the state byte limit",
  };
}

export function asyncTaskStateBytes(handle: number, task: AsyncTaskState): number {
  return encodePacket({
    handle,
    status: task.status,
    value: task.value,
    error: task.error,
  }).byteLength;
}

export function cancelledAsyncTask(): AsyncTaskState {
  return { status: 4, value: null, error: null };
}

export function isManagedAsyncTask(
  task: ManagedAsyncTask | AsyncTaskState,
): task is ManagedAsyncTask {
  return "waiters" in task;
}

export function applyAsyncResult(
  task: ManagedAsyncTask,
  result: AsyncTaskResult,
): void {
  switch (result.state) {
    case "complete":
      task.status = 2;
      task.value = result.value;
      break;
    case "fault":
      task.status = 3;
      task.error = `[${result.fault.code}] ${result.fault.message}`;
      break;
    case "cancelled":
      task.status = 4;
      break;
  }
}

export async function waitForAsyncTask(
  task: ManagedAsyncTask,
  timeoutMs: number | null,
  signal?: AbortSignal,
): Promise<boolean> {
  signal?.throwIfAborted();
  if (task.status >= 2) return false;
  if (timeoutMs === 0) return true;
  return new Promise<boolean>((resolve, reject) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const finish = (timedOut: boolean): void => {
      if (timer !== undefined) clearTimeout(timer);
      task.waiters.delete(settled);
      signal?.removeEventListener("abort", abort);
      resolve(timedOut);
    };
    const settled = (): void => finish(false);
    const abort = (): void => {
      if (timer !== undefined) clearTimeout(timer);
      task.waiters.delete(settled);
      signal?.removeEventListener("abort", abort);
      reject(signal?.reason);
    };
    task.waiters.add(settled);
    signal?.addEventListener("abort", abort, { once: true });
    if (timeoutMs !== null) {
      const deadline = performance.now() + timeoutMs;
      const tick = (): void => {
        const remaining = deadline - performance.now();
        if (remaining <= 0) {
          finish(true);
          return;
        }
        timer = globalThis.setTimeout(tick, Math.min(remaining, 0x7fff_ffff));
      };
      timer = globalThis.setTimeout(tick, Math.min(timeoutMs, 0x7fff_ffff));
    }
  });
}
