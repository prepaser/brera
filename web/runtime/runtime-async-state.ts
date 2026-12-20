import { encodePacket, type RuntimeValue } from "./protocol.js";
import {
  applyAsyncResult,
  asyncResultLimitTask,
  asyncTaskStateBytes,
  cancelledAsyncTask,
  isManagedAsyncTask,
  waitForAsyncTask,
  type AsyncTaskState,
  type ManagedAsyncTask,
} from "./runtime-async.js";
import {
  MAX_ASYNC_HANDLE,
  MAX_RETAINED_ASYNC_TASK_BYTES,
  MAX_RETAINED_ASYNC_TASKS,
  RUNTIME_SNAPSHOT_KIND,
  RUNTIME_SNAPSHOT_VERSION,
  type RuntimeSnapshotAsync,
  type RuntimeSnapshotEnvelope,
} from "./runtime-snapshot.js";
import type { AsyncTaskHandle } from "./async-pool.js";

export interface RuntimeAsyncStateOptions {
  readonly startTask: (
    functionName: string,
    arguments_: readonly RuntimeValue[],
    isCurrent?: () => boolean,
  ) => Promise<AsyncTaskHandle>;
  readonly isDisposed: () => boolean;
  readonly lifecycleEpoch: () => number;
  readonly onRevision: () => void;
}

export class RuntimeAsyncState {
  readonly #options: RuntimeAsyncStateOptions;
  readonly #asyncTasks = new Map<number, ManagedAsyncTask>();
  readonly #completedAsyncTasks = new Map<number, AsyncTaskState>();
  readonly #completedAsyncTaskBytes = new Map<number, number>();
  readonly #directAsyncTasks = new Set<AsyncTaskHandle>();
  #pendingDirectAsyncStarts = 0;
  #directAsyncGeneration = 0;
  #managedAsyncGeneration = 0;
  #nextAsyncHandle = 1;
  #activeAsyncTaskBytes = 0;
  #completedAsyncBytes = 0;
  #pendingManagedAsyncStarts = 0;
  #pendingManagedAsyncBytes = 0;
  readonly #managedStarts = new Set<Promise<number>>();

  constructor(options: RuntimeAsyncStateOptions) {
    this.#options = options;
  }

  async startTrackedTask(
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): Promise<AsyncTaskHandle> {
    const generation = this.#directAsyncGeneration;
    this.#pendingDirectAsyncStarts += 1;
    try {
      const task = await this.#options.startTask(
        functionName,
        arguments_,
        () => !this.#options.isDisposed() && generation === this.#directAsyncGeneration,
      );
      if (this.#options.isDisposed() || generation !== this.#directAsyncGeneration) {
        task.cancel();
      } else {
        this.#directAsyncTasks.add(task);
        void task.result.then(
          () => this.#directAsyncTasks.delete(task),
          () => this.#directAsyncTasks.delete(task),
        );
      }
      return task;
    } finally {
      this.#pendingDirectAsyncStarts -= 1;
    }
  }

  startManagedTask(
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): Promise<number> {
    const start = this.startManagedTaskInner(functionName, arguments_);
    this.#managedStarts.add(start);
    void start.finally(() => this.#managedStarts.delete(start)).catch(() => undefined);
    return start;
  }

  private async startManagedTaskInner(
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): Promise<number> {
    const handle = this.nextHandle();
    if (handle === null) throw new Error("async task handle space is exhausted");
    if (
      this.#asyncTasks.size +
        this.#completedAsyncTasks.size +
        this.#pendingManagedAsyncStarts >=
      MAX_RETAINED_ASYNC_TASKS
    ) {
      throw new Error(`async task state limit (${MAX_RETAINED_ASYNC_TASKS}) is exhausted`);
    }
    const reservedBytes = asyncTaskStateBytes(handle, asyncResultLimitTask());
    if (
      this.completedAsyncTaskBytesTotal() +
        this.#activeAsyncTaskBytes +
        this.#pendingManagedAsyncBytes +
        reservedBytes >
      MAX_RETAINED_ASYNC_TASK_BYTES
    ) {
      throw new Error(
        `async task state byte limit (${MAX_RETAINED_ASYNC_TASK_BYTES}) is exhausted`,
      );
    }
    const generation = this.#managedAsyncGeneration;
    const lifecycleEpoch = this.#options.lifecycleEpoch();
    this.#pendingManagedAsyncStarts += 1;
    this.#pendingManagedAsyncBytes += reservedBytes;
    let task: AsyncTaskHandle;
    try {
      task = await this.#options.startTask(
        functionName,
        arguments_,
        () => !this.#options.isDisposed() &&
          lifecycleEpoch === this.#options.lifecycleEpoch() &&
          generation === this.#managedAsyncGeneration,
      );
    } finally {
      this.#pendingManagedAsyncStarts -= 1;
      this.#pendingManagedAsyncBytes -= reservedBytes;
    }
    if (generation !== this.#managedAsyncGeneration) {
      task.cancel();
      await task.result.catch(() => undefined);
      if (
        !this.#options.isDisposed() &&
        lifecycleEpoch === this.#options.lifecycleEpoch() &&
        generation + 1 === this.#managedAsyncGeneration
      ) {
        this.#nextAsyncHandle = handle + 1;
        this.storeCompletedTask(handle, cancelledAsyncTask());
      }
      return handle;
    }
    this.#nextAsyncHandle = handle + 1;
    let managedStatus = 1;
    const managed: ManagedAsyncTask = {
      task,
      get status() {
        return this.task.status < 2 ? this.task.status : managedStatus;
      },
      set status(value: number) { managedStatus = value; },
      value: null,
      error: null,
      waiters: new Set(),
      reservedBytes,
    };
    this.#asyncTasks.set(handle, managed);
    this.#activeAsyncTaskBytes += reservedBytes;
    void task.result.then(
      (result) => {
        applyAsyncResult(managed, result);
        this.completeTask(handle, managed);
        for (const waiter of managed.waiters) waiter();
      },
      (error: unknown) => {
        managed.status = 3;
        managed.error = error instanceof Error ? error.message : String(error);
        this.completeTask(handle, managed);
        for (const waiter of managed.waiters) waiter();
      },
    );
    return handle;
  }

  status(handle: number): number {
    return this.task(handle).status;
  }

  async wait(handle: number, timeoutMs: number | null, signal?: AbortSignal): Promise<{
    status: number;
    value: RuntimeValue | null;
    error: string | null;
    timedOut: boolean;
  }> {
    signal?.throwIfAborted();
    const task = this.task(handle);
    const timedOut = isManagedAsyncTask(task)
      ? await waitForAsyncTask(task, timeoutMs, signal)
      : false;
    return {
      status: task.status,
      value: task.value,
      error: task.error,
      timedOut,
    };
  }

  cancel(handle: number): boolean {
    const task = this.#asyncTasks.get(handle);
    if (!task) {
      this.task(handle);
      return false;
    }
    task.task.cancel();
    return true;
  }

  release(handle: number): boolean {
    if (this.#asyncTasks.has(handle)) return false;
    this.task(handle);
    this.#completedAsyncTasks.delete(handle);
    this.#completedAsyncBytes -= this.#completedAsyncTaskBytes.get(handle) ?? 0;
    this.#completedAsyncTaskBytes.delete(handle);
    this.#options.onRevision();
    return true;
  }

  error(handle: number): string {
    return this.task(handle).error ?? "";
  }

  assertSnapshotable(sharedMemorySize: number): void {
    if (
      this.#asyncTasks.size > 0 ||
      this.#directAsyncTasks.size > 0 ||
      this.#pendingDirectAsyncStarts > 0 ||
      this.#pendingManagedAsyncStarts > 0
    ) {
      throw new Error("runtime snapshots cannot preserve async task handles");
    }
    if (sharedMemorySize > 0) {
      throw new Error("runtime snapshots cannot preserve shared memory handles");
    }
  }

  encodeSnapshot(runtime: Uint8Array, inputTimeoutRemaining: number | null, timePoint: bigint): Uint8Array {
    const tasks = [...this.#completedAsyncTasks]
      .sort(([left], [right]) => left - right)
      .map(([handle, task]) => ({
        handle,
        status: task.status,
        value: task.value,
        error: task.error,
      }));
    return encodePacket({
      kind: RUNTIME_SNAPSHOT_KIND,
      version: RUNTIME_SNAPSHOT_VERSION,
      runtime,
      inputTimeoutRemaining,
      timePoint,
      async: {
        nextHandle: this.#nextAsyncHandle,
        tasks,
      },
    } satisfies RuntimeSnapshotEnvelope);
  }

  snapshotState(): {
    readonly snapshot: RuntimeSnapshotAsync;
  } {
    return {
      snapshot: {
        nextHandle: this.#nextAsyncHandle,
        tasks: [...this.#completedAsyncTasks]
          .sort(([left], [right]) => left - right)
          .map(([handle, task]) => ({
            handle,
            status: task.status,
            value: task.value,
            error: task.error,
          })),
      },
    };
  }

  restoreSnapshot(snapshot: RuntimeSnapshotAsync): void {
    this.clearHistory();
    this.#nextAsyncHandle = snapshot.nextHandle;
    for (const task of snapshot.tasks) {
      this.storeCompletedTask(task.handle, {
        status: task.status,
        value: task.value,
        error: task.error,
      });
    }
  }

  clearHistory(): void {
    this.#completedAsyncTasks.clear();
    this.#completedAsyncTaskBytes.clear();
    this.#completedAsyncBytes = 0;
    this.#activeAsyncTaskBytes = 0;
    this.#nextAsyncHandle = 1;
    this.#options.onRevision();
  }

  cancelAll(): void {
    this.#directAsyncGeneration += 1;
    this.#managedAsyncGeneration += 1;
    for (const task of this.#asyncTasks.values()) task.task.cancel();
    for (const task of this.#directAsyncTasks) task.cancel();
  }

  async cancelManagedAndWait(): Promise<void> {
    this.#managedAsyncGeneration += 1;
    const tasks = [...this.#asyncTasks.values()].map(({ task }) => task);
    for (const task of tasks) task.cancel();
    await Promise.allSettled([...this.#managedStarts, ...tasks.map(({ result }) => result)]);
  }

  hasManagedTasks(): boolean {
    return this.#asyncTasks.size > 0 || this.#pendingManagedAsyncStarts > 0;
  }

  hasDirectTasks(): boolean {
    return this.#directAsyncTasks.size > 0 || this.#pendingDirectAsyncStarts > 0;
  }

  private task(handle: number): ManagedAsyncTask | AsyncTaskState {
    const task = this.#asyncTasks.get(handle) ?? this.#completedAsyncTasks.get(handle);
    if (!task) throw new Error(`async task handle ${handle} does not exist`);
    return task;
  }

  private completeTask(handle: number, task: ManagedAsyncTask): void {
    if (this.#asyncTasks.get(handle) !== task) return;
    this.#asyncTasks.delete(handle);
    this.#activeAsyncTaskBytes -= task.reservedBytes;
    if (!this.storeCompletedTask(handle, task)) {
      const overflow = asyncResultLimitTask();
      task.status = overflow.status;
      task.value = overflow.value;
      task.error = overflow.error;
      this.storeCompletedTask(handle, task);
    }
  }

  private nextHandle(): number | null {
    return this.#nextAsyncHandle <= MAX_ASYNC_HANDLE ? this.#nextAsyncHandle : null;
  }

  private completedAsyncTaskBytesTotal(): number {
    return this.#completedAsyncBytes;
  }

  private storeCompletedTask(handle: number, state: AsyncTaskState): boolean {
    const previousBytes = this.#completedAsyncTaskBytes.get(handle) ?? 0;
    const bytes = asyncTaskStateBytes(handle, state);
    if (
      this.completedAsyncTaskBytesTotal() - previousBytes + bytes >
        MAX_RETAINED_ASYNC_TASK_BYTES -
          this.#activeAsyncTaskBytes -
          this.#pendingManagedAsyncBytes
    ) return false;
    this.#completedAsyncTasks.set(handle, {
      status: state.status,
      value: state.value,
      error: state.error,
    });
    this.#completedAsyncTaskBytes.set(handle, bytes);
    this.#completedAsyncBytes += bytes - previousBytes;
    this.#options.onRevision();
    return true;
  }
}
