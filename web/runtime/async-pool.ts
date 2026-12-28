import type {
  RuntimeFault,
  RuntimeRequest,
  RuntimeValue,
} from "./protocol.js";
import { SharedMemoryRevisionError, WorkerTransport, type TransportOptions } from "./transport.js";
import { SharedMemoryStore, type SharedMemoryChange } from "./shared-memory.js";
import { MAX_QUICK_SAVE_BYTES } from "./continuation.js";
import { compileArtifactBlob } from "./compile-cache.js";

export const MAX_ASYNC_TASK_SNAPSHOT_BYTES = MAX_QUICK_SAVE_BYTES;
const UNSYNCHRONIZED_MEMORY = -1;

type LoadRequest = Extract<RuntimeRequest, { type: "load" | "loadArtifact" }>;
type StreamedLoadRequest = Extract<RuntimeRequest, { type: "loadStreamed" }>;
type TaskLoadRequest = LoadRequest | StreamedLoadRequest;
type StoredArtifactRequest = Omit<Extract<LoadRequest, { type: "loadArtifact" }>, "artifact"> & { readonly artifact: Uint8Array | Blob };

function taskLoadRequest(request: TaskLoadRequest | StoredArtifactRequest): TaskContext["request"] {
  if (request.type !== "loadArtifact") return request;
  return { ...request, artifact: request.artifact instanceof Blob ? request.artifact : compileArtifactBlob(request.artifact) };
}

export type AsyncTaskResult =
  | { state: "complete"; value: RuntimeValue }
  | { state: "fault"; fault: RuntimeFault }
  | { state: "cancelled" };

export interface AsyncTaskHandle {
  readonly result: Promise<AsyncTaskResult>;
  readonly status: 0 | 1 | 2 | 3 | 4;
  cancel(): void;
}

export function cancelledAsyncTaskHandle(): AsyncTaskHandle {
  return {
    result: Promise.resolve({ state: "cancelled" }),
    status: 4,
    cancel() {},
  };
}

interface TaskContext {
  readonly generation: number;
  readonly request: Exclude<TaskLoadRequest, { type: "loadArtifact" }> | { readonly type: "loadArtifact"; readonly cacheIdentity: string; readonly artifact: Blob };
  readonly sourceTexts: readonly string[] | null;
}

interface TaskJob {
  readonly context: TaskContext;
  snapshot: Uint8Array | null;
  snapshotBytes: number;
  readonly functionName: string;
  readonly arguments: readonly RuntimeValue[];
  readonly resolve: (result: AsyncTaskResult) => void;
  readonly reject: (error: Error) => void;
  slot: TaskSlot | null;
  cancelled: boolean;
  started: boolean;
  status: 0 | 1 | 2 | 3 | 4;
  parked: boolean;
  readonly result: Promise<AsyncTaskResult>;
}

interface TaskSlot {
  readonly transport: WorkerTransport;
  generation: number;
  job: TaskJob | null;
  memoryRevision: number;
}

export class AdaptiveTaskPool {
  readonly #transportOptions: TransportOptions;
  readonly #stepBudget: number;
  readonly #jitEnabled: (() => boolean) | undefined;
  readonly #maxWorkers: number;
  readonly #slots: TaskSlot[] = [];
  readonly #queue: TaskJob[] = [];
  readonly #sharedMemory: SharedMemoryStore;
  #context: TaskContext | null = null;
  #generation = 0;
  #disposed = false;
  #snapshotBytes = 0;
  #paused = false;
  #pauseError: Error | null = null;
  #refreshes = 0;
  readonly #waiters = new Set<() => void>();

  constructor(
    options: TransportOptions & { stepBudget?: number; jitEnabled?: () => boolean } = {},
    sharedMemory = new SharedMemoryStore(),
  ) {
    this.#transportOptions = {
      ...(options.workerSource ? { workerSource: options.workerSource } : {}),
      ...(options.workerReadyTimeoutMs === undefined
        ? {}
        : { workerReadyTimeoutMs: options.workerReadyTimeoutMs }),
      ...(options.workerRequestTimeoutMs === undefined
        ? {}
        : { workerRequestTimeoutMs: options.workerRequestTimeoutMs }),
      ...(options.workerCompileTimeoutMs === undefined
        ? {}
        : { workerCompileTimeoutMs: options.workerCompileTimeoutMs }),
    };
    this.#stepBudget = options.stepBudget ?? 100_000;
    this.#jitEnabled = options.jitEnabled;
    this.#maxWorkers = adaptiveWorkerLimit();
    this.#sharedMemory = sharedMemory;
  }

  configure(request: LoadRequest): void;
  configure(request: StreamedLoadRequest, sourceTexts: readonly string[]): void;
  configure(request: TaskLoadRequest, sourceTexts?: readonly string[]): void {
    this.ensureActive();
    const streamed = request.type === "loadStreamed";
    if (streamed !== (sourceTexts !== undefined)) {
      throw new Error(streamed
        ? "streamed async task load requires source texts"
        : "source texts are only valid for streamed async task loads");
    }
    this.#context = {
      generation: ++this.#generation,
      request: taskLoadRequest(request),
      sourceTexts: sourceTexts === undefined ? null : Object.freeze([...sourceTexts]),
    };
  }

  promoteArtifact(request: StoredArtifactRequest): void {
    this.ensureActive();
    const current = this.#context;
    if (!current || current.request.cacheIdentity !== request.cacheIdentity) return;
    this.#context = { generation: current.generation, request: taskLoadRequest(request), sourceTexts: null };
  }

  submitOwned(
    snapshot: Uint8Array,
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): AsyncTaskHandle {
    this.ensureActive();
    if (!this.#context) throw new Error("async task pool is not configured");
    const snapshotBudget = MAX_ASYNC_TASK_SNAPSHOT_BYTES * this.#maxWorkers;
    if (snapshot.byteLength > MAX_ASYNC_TASK_SNAPSHOT_BYTES ||
      this.#snapshotBytes + snapshot.byteLength > snapshotBudget) {
      throw new Error(
        `async task snapshot byte limit (${snapshotBudget}) is exhausted`,
      );
    }
    let resolve!: (result: AsyncTaskResult) => void;
    let reject!: (error: Error) => void;
    const result = new Promise<AsyncTaskResult>((resolve_, reject_) => {
      resolve = resolve_;
      reject = reject_;
    });
    // A decoded snapshot normally shares its buffer with the small response header.
    const buffer = snapshot.buffer;
    const owned = buffer instanceof ArrayBuffer && buffer.byteLength <= snapshot.byteLength * 2 &&
      buffer.byteLength <= MAX_ASYNC_TASK_SNAPSHOT_BYTES && this.#snapshotBytes + buffer.byteLength <= snapshotBudget
      ? structuredClone(snapshot, { transfer: [buffer] })
      : snapshot.slice();
    this.#snapshotBytes += owned.buffer.byteLength;
    const job: TaskJob = {
      context: this.#context,
      snapshot: owned,
      snapshotBytes: owned.buffer.byteLength,
      functionName,
      arguments: [...arguments_],
      resolve,
      reject,
      slot: null,
      cancelled: false,
      started: false,
      status: 0,
      parked: false,
      result,
    };
    this.#queue.push(job);
    this.schedule();
    return Object.freeze({
      result,
      get status() { return job.status; },
      cancel: () => this.cancel(job),
    });
  }

  async pause(): Promise<{ resume(): void }> {
    this.ensureActive();
    if (this.#paused) throw new Error("async task pool is already paused");
    this.#paused = true;
    this.#pauseError = null;
    try {
      while (this.#refreshes > 0 || this.#slots.some(({ job }) => job && !job.parked)) {
        await this.changed();
        if (this.#pauseError) throw this.#pauseError;
        this.ensureActive();
      }
      if (this.#pauseError) throw this.#pauseError;
    } catch (error) {
      this.resume();
      throw error;
    }
    let resumed = false;
    return { resume: () => {
      if (resumed) return;
      resumed = true;
      this.resume();
    } };
  }

  async cancelAllAndWait(): Promise<void> {
    const jobs = [...this.#queue, ...this.#slots.flatMap(({ job }) => job ? [job] : [])];
    for (const job of jobs) this.cancel(job);
    await Promise.all(jobs.map(({ result }) => result));
  }

  private cancel(job: TaskJob): void {
    if (job.cancelled || job.status >= 2) return;
    job.cancelled = true;
    if (!job.slot) {
      this.removeQueued(job);
      this.release(job);
      this.finish(job, { state: "cancelled" });
    } else {
      job.parked = false;
      if (!job.started) job.slot.transport.cancelCompile();
    }
    this.signal();
  }

  private finish(job: TaskJob, result: AsyncTaskResult): void {
    job.status = result.state === "complete" ? 2 : result.state === "fault" ? 3 : 4;
    job.resolve(result);
  }

  private fail(job: TaskJob, error: unknown): void {
    job.status = 3;
    job.reject(asError(error));
  }

  private changed(): Promise<void> {
    return new Promise((resolve) => this.#waiters.add(resolve));
  }

  private signal(): void {
    for (const resolve of this.#waiters) resolve();
    this.#waiters.clear();
  }

  private resume(): void {
    this.#paused = false;
    this.signal();
    this.schedule();
  }

  private async checkpoint(job: TaskJob): Promise<void> {
    while (this.#paused && !job.cancelled && !this.#disposed) {
      if (!job.parked) {
        job.parked = true;
        this.signal();
      }
      await this.changed();
    }
    job.parked = false;
  }

  async refreshSharedMemory(releaseIdle = false, change?: SharedMemoryChange): Promise<void> {
    while (this.#paused && !this.#disposed) await this.changed();
    this.ensureActive();
    this.#refreshes += 1;
    try {
      this.pruneFailedSlots();
      const revision = this.#sharedMemory.revision;
      const slots = this.#slots.filter((slot) => slot.job
        ? slot.job.started && slot.memoryRevision !== revision
        : releaseIdle && slot.memoryRevision !== UNSYNCHRONIZED_MEMORY);
      let entries: ReturnType<SharedMemoryStore["descriptors"]> | undefined;
      await Promise.all(
        slots.map(async (slot) => {
          const idle = slot.job === null;
          const previousRevision = slot.memoryRevision;
          if (idle) slot.memoryRevision = UNSYNCHRONIZED_MEMORY;
          try {
            const delta = !idle && change?.revision === revision && change.previousRevision === previousRevision ? change : undefined;
            if (!idle && !delta) entries ??= this.#sharedMemory.descriptors();
            try {
              await slot.transport.syncSharedMemory(revision, idle ? [] : entries ?? [], delta);
              if (!idle) slot.memoryRevision = revision;
            } catch (error) {
              if (!delta || !(error instanceof SharedMemoryRevisionError)) throw error;
              const currentRevision = this.#sharedMemory.revision;
              await slot.transport.syncSharedMemory(currentRevision, this.#sharedMemory.descriptors());
              slot.memoryRevision = currentRevision;
            }
          } catch (error) {
            if (!slot.transport.failed) {
              if (idle && slot.memoryRevision === UNSYNCHRONIZED_MEMORY) slot.memoryRevision = previousRevision;
              throw error;
            }
            this.removeSlot(slot);
            if (this.#paused) throw error;
          }
        }),
      );
    } catch (error) {
      if (this.#paused) this.#pauseError = asError(error);
      throw error;
    } finally {
      this.#refreshes -= 1;
      this.signal();
    }
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const job of this.#queue.splice(0)) {
      job.cancelled = true;
      this.release(job);
      this.finish(job, { state: "cancelled" });
    }
    for (const slot of this.#slots) {
      if (slot.job) {
        slot.job.cancelled = true;
        this.release(slot.job);
        this.finish(slot.job, { state: "cancelled" });
      }
      slot.transport.dispose();
    }
    this.#slots.length = 0;
    this.#context = null;
    this.signal();
  }

  private schedule(): void {
    if (this.#disposed || this.#paused) return;
    this.pruneFailedSlots();
    for (;;) {
      const job = this.#queue.shift();
      if (!job) return;
      if (job.cancelled) continue;
      let slot = this.#slots.find(({ job: active }) => active === null);
      if (!slot && this.#slots.length < this.#maxWorkers) {
        try {
          slot = {
            transport: new WorkerTransport(this.#transportOptions),
            generation: 0,
            job: null,
            memoryRevision: UNSYNCHRONIZED_MEMORY,
          };
        } catch (error) {
          this.release(job);
          this.fail(job, error);
          continue;
        }
        this.#slots.push(slot);
      }
      if (!slot) {
        this.#queue.unshift(job);
        return;
      }
      slot.job = job;
      job.slot = slot;
      void this.run(slot, job);
    }
  }

  private async run(slot: TaskSlot, job: TaskJob): Promise<void> {
    let snapshotRestored = false;
    try {
      await this.checkpoint(job);
      if (job.cancelled) { this.finish(job, { state: "cancelled" }); return; }
      if (slot.generation !== job.context.generation) {
        const stored = job.context.request;
        const request = stored.type === "loadArtifact"
          ? { ...stored, artifact: new Uint8Array(await stored.artifact.arrayBuffer()) }
          : stored;
        await this.checkpoint(job);
        if (job.cancelled || this.#disposed) { this.finish(job, { state: "cancelled" }); return; }
        const response = job.context.sourceTexts
          ? await slot.transport.requestStreamed(request as StreamedLoadRequest, job.context.sourceTexts)
          : await slot.transport.request(request as LoadRequest);
        if (response.type === "error") throw new Error(response.message);
        if (response.type === "compileFailed") {
          throw new Error(
            response.diagnostics.map(({ code, message }) => `[${code}] ${message}`).join("\n"),
          );
        }
        if (response.type !== "loaded") {
          throw new Error(`unexpected async load response ${response.type}`);
        }
        slot.generation = job.context.generation;
      }
      if (job.cancelled) {
        this.finish(job, { state: "cancelled" });
        return;
      }
      await this.checkpoint(job);
      if (job.cancelled) { this.finish(job, { state: "cancelled" }); return; }
      if (!job.snapshot) throw new Error("async task snapshot was released");
      const restore = slot.transport.prepare({ type: "restore", data: job.snapshot });
      // Keep the admission charge until the Worker acknowledges the transfer.
      job.snapshot = null;
      let response = await slot.transport.requestPrepared(restore);
      this.release(job);
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "restored") {
        throw new Error(`unexpected async restore response ${response.type}`);
      }
      snapshotRestored = true;
      if (job.cancelled) {
        this.finish(job, { state: "cancelled" });
        return;
      }
      await this.checkpoint(job);
      if (job.cancelled) { this.finish(job, { state: "cancelled" }); return; }
      while (slot.memoryRevision !== this.#sharedMemory.revision || this.#paused) {
        await this.checkpoint(job);
        if (job.cancelled) { this.finish(job, { state: "cancelled" }); return; }
        const revision = this.#sharedMemory.revision;
        if (slot.memoryRevision === revision) continue;
        await slot.transport.syncSharedMemory(revision, this.#sharedMemory.descriptors());
        slot.memoryRevision = revision;
      }
      job.started = true;
      response = await slot.transport.request({
        type: "taskStartOwned",
        function: job.functionName,
        arguments: [...job.arguments],
      });
      if (response.type === "taskStarted" || response.type === "taskEvent") snapshotRestored = false;
      if (response.type === "error") throw new Error(response.message);
      if (response.type === "taskEvent") {
        this.finish(job, job.cancelled ? { state: "cancelled" } : taskResult(response));
        return;
      }
      if (response.type !== "taskStarted") {
        throw new Error(`unexpected async start response ${response.type}`);
      }
      job.status = 1;
      for (;;) {
        await this.checkpoint(job);
        response = await slot.transport.request(job.cancelled
          ? { type: "taskCancel" }
          : { type: "taskRun", budget: this.#stepBudget, ...(this.#jitEnabled?.() ? { jitEnabled: true } : {}) });
        if (response.type === "error") throw new Error(response.message);
        if (response.type !== "taskEvent") {
          throw new Error(`unexpected async task response ${response.type}`);
        }
        if (response.state === "running") continue;
        if (job.cancelled && response.state !== "cancelled") {
          response = await slot.transport.request({ type: "taskCancel" });
          if (response.type !== "taskEvent" || response.state === "running") {
            throw new Error("unexpected async cancellation response");
          }
        }
        this.finish(job, job.cancelled ? { state: "cancelled" } : taskResult(response));
        return;
      }
    } catch (error) {
      if (job.cancelled || this.#disposed) {
        if (!slot.transport.failed) this.removeSlot(slot);
        this.finish(job, { state: "cancelled" });
      } else {
        if (this.#paused) this.#pauseError = asError(error);
        this.fail(job, error);
      }
    } finally {
      this.release(job);
      job.slot = null;
      if (slot.job === job) slot.job = null;
      if (snapshotRestored || slot.transport.failed) {
        this.removeSlot(slot);
      }
      this.signal();
      this.schedule();
    }
  }

  private removeQueued(job: TaskJob): void {
    const index = this.#queue.indexOf(job);
    if (index >= 0) this.#queue.splice(index, 1);
  }

  private release(job: TaskJob): void {
    this.#snapshotBytes -= job.snapshotBytes;
    job.snapshotBytes = 0;
    job.snapshot = null;
  }

  private pruneFailedSlots(): void {
    for (const slot of [...this.#slots]) {
      if (slot.job === null && slot.transport.failed) this.removeSlot(slot);
    }
  }

  private removeSlot(slot: TaskSlot): void {
    const index = this.#slots.indexOf(slot);
    if (index >= 0) this.#slots.splice(index, 1);
    slot.transport.dispose();
  }

  private ensureActive(): void {
    if (this.#disposed) throw new Error("async task pool disposed");
  }
}

function adaptiveWorkerLimit(): number {
  const concurrency = Math.max(2, Math.trunc(navigator.hardwareConcurrency || 2));
  return Math.min(8, Math.max(1, concurrency - 1));
}

function taskResult(
  response: Extract<import("./protocol.js").RuntimeResponse, { type: "taskEvent" }>,
): AsyncTaskResult {
  switch (response.state) {
    case "complete":
      if (!response.value) throw new Error("async task completed without a value");
      return { state: "complete", value: response.value };
    case "fault":
      if (!response.fault) throw new Error("async task faulted without a fault payload");
      return { state: "fault", fault: response.fault };
    case "cancelled":
      return { state: "cancelled" };
    default:
      throw new Error(`invalid terminal async task state ${response.state}`);
  }
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}
