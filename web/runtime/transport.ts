import type { LaunchTiming } from "./launch-timing.js";
import type {
  RuntimeRequest,
  RuntimeResponse,
  WorkerMessage,
  GraphicsReadCache,
  HostRequest,
  HostResponse,
} from "./protocol.js";
import {
  PROTOCOL_VERSION,
  assertRequest,
  assertResponse,
  isWorkerFailure,
  assertWorkerMessage,
  assertWorkerReady,
  decodePacket,
  encodeRuntimePacket,
} from "./protocol.js";
import type { SharedMemoryChange, SharedMemoryDescriptor } from "./shared-memory.js";
import { createReferencedCompileSourceSession, type CompileSourceSession } from "./compile-source-store.js";
import {
  COMPILE_SOURCE_CHUNK_BYTES,
  isCompileSourceRequest,
  type CompileSourceReadAheadChunk,
  type CompileSourceRequest,
} from "./compile-source-transfer.js";

export interface TransportOptions {
  workerSource?: string;
  onCompileProgress?: (progress: WorkerCompileProgress) => void;
  onFailure?: (error: Error) => void;
  workerReadyTimeoutMs?: number;
  workerRequestTimeoutMs?: number;
  workerCompileTimeoutMs?: number;
}

export interface WorkerCompileProgress {
  readonly phase: string;
  readonly completed: number;
  readonly total: number;
  readonly retainedSourceBytes: bigint;
  readonly instructionCount: number;
}

export interface WorkerExecutionOptions {
  saveFiles?: boolean;
  cacheGraphics: boolean;
  graphicsRead?: GraphicsReadCache;
  onExchanges?: (exchanges: [HostRequest, HostResponse][]) => void | Promise<void>;
}

interface CompileCancelMessage {
  readonly type: "compileCancel";
  readonly protocol: typeof PROTOCOL_VERSION;
  readonly id: number;
}

const PREPARED_REQUEST = Symbol("prepared-request");
const SHARED_MEMORY_SYNC_TIMEOUT_MS = 5_000;
const DEFAULT_WORKER_READY_TIMEOUT_MS = 30_000;
const DEFAULT_WORKER_REQUEST_TIMEOUT_MS = 30_000;
const DEFAULT_WORKER_COMPILE_TIMEOUT_MS = 300_000;
const MAX_BOOTSTRAP_WASM_BYTES = 64 * 1024 * 1024;
const bootstrapAssets = new WeakMap<object, Uint8Array>();

export class SharedMemoryRevisionError extends Error {}

export interface PreparedRequest {
  readonly timing?: LaunchTiming;
  readonly measureArtifact?: boolean;
  readonly packet: Uint8Array;
  readonly [PREPARED_REQUEST]: true;
}

export class WorkerTransport {
  readonly #worker: Worker;
  readonly #sourceSessions = new Map<number, { session: CompileSourceSession; reading: boolean }>();
  readonly #sourceCreations = new Set<AbortController>();
  readonly #pending = new Map<
    number,
    {
      resolve: (response: RuntimeResponse) => void;
      reject: (error: Error) => void;
      timer: number | null;
      onReply?: (timing?: Float64Array) => void;
      onExchanges?: (exchanges: [HostRequest, HostResponse][]) => void | Promise<void>;
    }
  >();
  readonly #ready: Promise<void>;
  readonly #onCompileProgress:
    | ((progress: WorkerCompileProgress) => void)
    | undefined;
  readonly #onFailure: ((error: Error) => void) | undefined;
  #resolveReady: (() => void) | null = null;
  #rejectReady: ((error: Error) => void) | null = null;
  #readyTimer: number | null = null;
  #sequence = 0;
  #sharedMemorySync: {
    revision: number;
    resolve: () => void;
    reject: (error: Error) => void;
  } | null = null;
  #sharedMemorySyncTail: Promise<void> = Promise.resolve();
  #disposed = false;
  #failure: Error | null = null;
  #failureNotified = false;
  #bootstrapSent = false;
  #compileMemory: number | undefined;

  get compileMemory(): number | undefined {
    return this.#compileMemory;
  }
  readonly #workerReadyTimeoutMs: number;
  readonly #workerRequestTimeoutMs: number;
  readonly #workerCompileTimeoutMs: number;

  constructor(options: TransportOptions = {}) {
    this.#onCompileProgress = options.onCompileProgress;
    this.#onFailure = options.onFailure;
    this.#workerReadyTimeoutMs = timeoutOption(
      options.workerReadyTimeoutMs,
      DEFAULT_WORKER_READY_TIMEOUT_MS,
      "workerReadyTimeoutMs",
    );
    this.#workerRequestTimeoutMs = timeoutOption(
      options.workerRequestTimeoutMs,
      DEFAULT_WORKER_REQUEST_TIMEOUT_MS,
      "workerRequestTimeoutMs",
    );
    this.#workerCompileTimeoutMs = timeoutOption(
      options.workerCompileTimeoutMs,
      DEFAULT_WORKER_COMPILE_TIMEOUT_MS,
      "workerCompileTimeoutMs",
    );
    const source = options.workerSource ?? globalThis.__BRERA_WORKER_SOURCE__;
    if (!source) throw new Error("Brera worker source is unavailable");
    const url = URL.createObjectURL(
      new Blob([source], { type: "text/javascript" }),
    );
    try {
      this.#worker = new Worker(url);
    } finally {
      URL.revokeObjectURL(url);
    }
    this.#ready = new Promise((resolve, reject) => {
      this.#resolveReady = resolve;
      this.#rejectReady = reject;
    });
    void this.#ready.catch(() => undefined);
    this.#worker.onmessage = async (event: MessageEvent<unknown>) => {
      try {
        if (isWorkerBootstrapRequest(event.data)) {
          this.bootstrap(event.data);
          return;
        }
        if (isCompileSourceRequest(event.data)) {
          void this.replyCompileSource(event.data);
          return;
        }
        if (isSharedMemorySyncedMessage(event.data)) {
          const pending = this.#sharedMemorySync;
          if (pending?.revision === event.data.revision) {
            this.#sharedMemorySync = null;
            if (event.data.error === "shared memory revision mismatch") pending.reject(new SharedMemoryRevisionError(event.data.error));
            else if (event.data.error) pending.reject(new Error(event.data.error));
            else pending.resolve();
          }
          return;
        }
        if (isCompileProgressMessage(event.data)) {
          if (this.#pending.has(event.data.id)) {
            try {
              this.#onCompileProgress?.({
                phase: event.data.phase,
                completed: event.data.completed,
                total: event.data.total,
                retainedSourceBytes: event.data.retainedSourceBytes,
                instructionCount: event.data.instructionCount,
              });
            } catch (error) {
              try {
                console.error("worker compile progress callback failed", error);
              } catch {
                // Observer failures must not affect transport health.
              }
            }
          }
          return;
        }
        if (
          !event.data ||
          typeof event.data !== "object" ||
          !("id" in event.data)
        ) {
          if (isWorkerFailure(event.data)) {
            this.fail(new Error(`Brera worker initialization failed: ${event.data.message}`));
            return;
          }
          const ready = assertWorkerReady(event.data);
          if (ready.protocol !== PROTOCOL_VERSION) {
            throw new Error(
              `Brera protocol mismatch: expected ${PROTOCOL_VERSION}, received ${ready.protocol}`,
            );
          }
          this.clearReadyTimer();
          this.#resolveReady?.();
          this.#resolveReady = null;
          this.#rejectReady = null;
          return;
        }
        const message = assertWorkerMessage(event.data);
        const pending = this.#pending.get(message.id);
        if (!pending) return;
        pending.onReply?.(message.artifactTiming);
        const response = assertResponse(decodePacket(message.packet));
        if (response.type === "loaded" || response.type === "reloadPrepared") this.#compileMemory = message.compileMemory;
        if (pending.timer !== null) globalThis.clearTimeout(pending.timer);
        pending.timer = null;
        if (message.graphicsExchanges?.length) await pending.onExchanges?.(message.graphicsExchanges);
        if (this.#pending.get(message.id) !== pending) return;
        this.#pending.delete(message.id);
        pending.resolve(response);
      } catch (error) {
        this.fail(asError(error));
      }
    };
    this.#worker.onerror = (event) => {
      this.fail(new Error(event.message || "Brera worker failed"));
    };
    this.#worker.onmessageerror = () => {
      this.fail(new Error("Brera worker message decoding failed"));
    };
    this.#readyTimer = globalThis.setTimeout(() => {
      this.fail(
        new Error(
          `Brera worker ready timed out after ${this.#workerReadyTimeoutMs} ms`,
        ),
      );
    }, this.#workerReadyTimeoutMs);
  }

  get failed(): boolean {
    return this.#failure !== null;
  }

  async request(request: RuntimeRequest, execution?: WorkerExecutionOptions, timing?: LaunchTiming): Promise<RuntimeResponse> {
    return this.requestStored(this.prepare(request, timing), undefined, undefined, undefined, execution);
  }

  async requestStreamed(
    request: RuntimeRequest,
    sources: readonly string[],
    timing?: LaunchTiming,
  ): Promise<RuntimeResponse> {
    if (!Array.isArray(sources) || sources.some((source) => typeof source !== "string")) {
      throw new Error("streamed compile sources must be strings");
    }
    return this.requestPrepared(this.prepare(request, timing), sources);
  }

  cancelCompile(): void {
    const error = new DOMException("compile superseded", "AbortError");
    for (const controller of this.#sourceCreations) controller.abort(error);
    for (const id of this.#sourceSessions.keys()) {
      const pending = this.#pending.get(id);
      if (!pending) continue;
      this.#pending.delete(id);
      this.#sourceSessions.delete(id);
      if (pending.timer !== null) globalThis.clearTimeout(pending.timer);
      try {
        this.#worker.postMessage({ type: "compileCancel", protocol: PROTOCOL_VERSION, id } satisfies CompileCancelMessage);
      } catch {
        // A worker failure will reject the request through the normal failure path.
      }
      pending.reject(error);
    }
  }

  prepare(request: RuntimeRequest, timing?: LaunchTiming): PreparedRequest {
    assertRequest(request);
    return {
      packet: encodeRuntimePacket(request),
      [PREPARED_REQUEST]: true,
      ...(timing ? { timing, measureArtifact: request.type === "loadArtifact" } : {}),
    };
  }

  async requestPrepared(
    prepared: PreparedRequest,
    compileSources?: readonly string[],
  ): Promise<RuntimeResponse> {
    this.ensureAvailable();
    if (prepared[PREPARED_REQUEST] !== true) throw new Error("invalid prepared request");
    if (compileSources === undefined) return this.requestStored(prepared);
    const controller = new AbortController();
    this.#sourceCreations.add(controller);
    let timer: number | null = null;
    let sources: CompileSourceSession | undefined;
    try {
      await this.waitForReady(controller.signal);
      this.ensureAvailable();
      const deadline = performance.now() + this.#workerCompileTimeoutMs;
      timer = globalThis.setTimeout(() => controller.abort(new Error("compile source preparation timed out")), this.#workerCompileTimeoutMs);
      sources = createReferencedCompileSourceSession(compileSources, controller.signal);
      controller.signal.throwIfAborted();
      return await this.requestStored(prepared, sources, deadline, controller.signal);
    } finally {
      if (timer !== null) globalThis.clearTimeout(timer);
      this.#sourceCreations.delete(controller);
      if (sources) {
        try { await sources.delete(); } catch { await sources.close(); }
      }
    }
  }

  private async requestStored(
    prepared: PreparedRequest,
    sources?: CompileSourceSession,
    compileDeadline?: number,
    signal?: AbortSignal,
    execution?: WorkerExecutionOptions,
  ): Promise<RuntimeResponse> {
    this.ensureAvailable();
    if (prepared[PREPARED_REQUEST] !== true) {
      throw new Error("invalid prepared request");
    }
    if (prepared.packet.byteLength === 0) throw new Error("prepared request has already been consumed");
    await this.waitForReady(signal);
    this.ensureAvailable();
    signal?.throwIfAborted();
    if (compileDeadline !== undefined && performance.now() >= compileDeadline) {
      throw new Error("compile source preparation timed out");
    }
    const id = ++this.#sequence;
    const bytes = prepared.packet;
    const packet =
      bytes.buffer instanceof ArrayBuffer &&
      bytes.byteOffset === 0 &&
      bytes.byteLength === bytes.buffer.byteLength
        ? bytes.buffer
        : (bytes.slice().buffer as ArrayBuffer);
    const response = new Promise<RuntimeResponse>((resolve, reject) => {
      const timeoutMs = compileDeadline === undefined
        ? this.#workerRequestTimeoutMs
        : Math.max(1, compileDeadline - performance.now());
      const pending = { resolve, reject, timer: null as number | null,
        ...(prepared.timing ? { onReply: prepared.timing.worker(packet.byteLength) } : {}),
        ...(execution?.onExchanges ? { onExchanges: execution.onExchanges } : {}) };
      this.#pending.set(id, pending);
      if (sources) this.#sourceSessions.set(id, { session: sources, reading: false });
      try {
        this.#worker.postMessage({
          id,
          packet,
          ...(prepared.measureArtifact ? { measureArtifact: true } : {}),
          ...(sources ? { compileSourceCount: sources.length } : {}),
          ...(execution?.saveFiles ? { saveFiles: true } : {}),
          ...(execution?.cacheGraphics ? { cacheGraphics: true } : {}),
          ...(execution?.graphicsRead ? { graphicsRead: execution.graphicsRead } : {}),
        } satisfies WorkerMessage & { compileSourceCount?: number },
        execution?.graphicsRead ? [packet, execution.graphicsRead.data] : [packet]);
      } catch (error) {
        this.fail(asError(error));
        return;
      }
      if (this.#pending.get(id) === pending) {
        pending.timer = globalThis.setTimeout(() => {
          if (this.#pending.get(id) !== pending) return;
          this.fail(
            new Error(`Brera worker request timed out after ${sources ? this.#workerCompileTimeoutMs : this.#workerRequestTimeoutMs} ms`),
          );
        }, timeoutMs);
      }
    });
    try { return await response; } finally { this.#sourceSessions.delete(id); }
  }

  private waitForReady(signal?: AbortSignal): Promise<void> {
    if (!signal) {
      return this.#ready;
    }
    signal.throwIfAborted();
    let abort: (() => void) | undefined;
    return Promise.race([
      this.#ready,
      new Promise<never>((_, reject) => {
        abort = () => reject(signal.reason);
        signal.addEventListener("abort", abort, { once: true });
      }),
    ])
      .finally(() => {
        if (abort) signal.removeEventListener("abort", abort);
      })
      .then(() => {
        signal.throwIfAborted();
      });
  }

  private async replyCompileSource(request: CompileSourceRequest): Promise<void> {
    const active = this.#sourceSessions.get(request.id);
    if (!active || !this.#pending.has(request.id)) return;
    if (active.reading) {
      this.fail(new Error("overlapping compile source requests"));
      return;
    }
    active.reading = true;
    try {
      const readAhead = (active.session as CompileSourceSession & {
        readAhead?: (index: number) => Promise<readonly CompileSourceReadAheadChunk[]>;
      }).readAhead;
      if (request.offset === 0 && readAhead) {
        const chunks = await readAhead.call(active.session, request.index);
        if (chunks.length < 1 || chunks.length > 32) {
          throw new Error("invalid compile source read-ahead batch");
        }
        let bytes = 0;
        const transfer: ArrayBuffer[] = [];
        const normalized: CompileSourceReadAheadChunk[] = [];
        const seen = new Set<ArrayBuffer>();
        for (let index = 0; index < chunks.length; index += 1) {
          const chunk = chunks[index]!;
          if (chunk.type !== "compileSourceChunk"
            || chunk.index !== request.index + index
            || chunk.offset !== 0
            || !Number.isSafeInteger(chunk.codeUnits)
            || chunk.codeUnits < 0
            || !(chunk.data instanceof ArrayBuffer)
            || typeof chunk.checksum !== "string"
            || seen.has(chunk.data)) {
            throw new Error("invalid compile source read-ahead chunk");
          }
          bytes += chunk.data.byteLength;
          if (bytes > COMPILE_SOURCE_CHUNK_BYTES) {
            throw new Error("compile source read-ahead batch exceeds size limit");
          }
          seen.add(chunk.data);
          transfer.push(chunk.data);
          normalized.push({ ...chunk, id: request.id });
        }
        if (this.#sourceSessions.get(request.id) !== active || !this.#pending.has(request.id)) return;
        this.#worker.postMessage(
          { type: "compileSourceBatch", id: request.id, chunks: normalized },
          transfer,
        );
        return;
      }
      const chunk = await active.session.readChunk(request.index, request.offset);
      if (this.#sourceSessions.get(request.id) !== active || !this.#pending.has(request.id)) return;
      this.#worker.postMessage({ ...chunk, id: request.id }, [chunk.data]);
    } catch (error) {
      if (this.#sourceSessions.get(request.id) !== active || !this.#pending.has(request.id)) return;
      try {
        this.#worker.postMessage({ type: "compileSourceError", id: request.id, message: asError(error).message });
      } catch (failure) { this.fail(asError(failure)); }
    } finally {
      active.reading = false;
    }
  }

  private bootstrap(request: WorkerBootstrapRequest): void {
    if (this.#bootstrapSent) {
      this.fail(new Error("Brera worker requested bootstrap more than once"));
      return;
    }
    if (request.protocol !== PROTOCOL_VERSION) {
      this.fail(new Error(`Brera worker bootstrap protocol mismatch: expected ${PROTOCOL_VERSION}, received ${request.protocol}`));
      return;
    }
    this.#bootstrapSent = true;
    try {
      const wasm = readBootstrapWasm();
      this.#worker.postMessage(
        { type: "workerBootstrap", protocol: PROTOCOL_VERSION, wasm },
        [wasm],
      );
    } catch (error) {
      this.fail(asError(error));
    }
  }

  async syncSharedMemory(
    revision: number,
    entries: readonly SharedMemoryDescriptor[],
    change?: SharedMemoryChange,
  ): Promise<void> {
    const sync = this.#sharedMemorySyncTail.catch(() => undefined).then(async () => {
      this.ensureAvailable();
      await this.#ready;
      this.ensureAvailable();
      const acknowledged = new Promise<void>((resolve, reject) => {
        this.#sharedMemorySync = { revision, resolve, reject };
      });
      try {
        this.#worker.postMessage(change ? {
          type: "sharedMemoryChange",
          change,
        } satisfies SharedMemoryChangeMessage : {
          type: "sharedMemorySync",
          revision,
          entries: entries.map(({ handle, elementType, buffer }) => ({
            handle,
            elementType,
            buffer,
          })),
        } satisfies SharedMemorySyncMessage);
      } catch (error) {
        const failure = asError(error);
        this.fail(failure);
        throw failure;
      }
      let timer: number | undefined;
      try {
        await Promise.race([
          acknowledged,
          new Promise<never>((_, reject) => {
            timer = globalThis.setTimeout(() => {
              const error = new Error("worker shared memory sync timed out");
              this.fail(error);
              reject(error);
            }, SHARED_MEMORY_SYNC_TIMEOUT_MS);
          }),
        ]);
      } finally {
        if (timer !== undefined) globalThis.clearTimeout(timer);
      }
    });
    this.#sharedMemorySyncTail = sync;
    return sync;
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    const error = new Error("worker transport disposed");
    this.terminate(error, false);
  }

  private terminate(error: Error, failure: boolean): void {
    for (const controller of this.#sourceCreations) controller.abort(error);
    this.clearReadyTimer();
    this.#worker.terminate();
    if (failure) this.#rejectReady?.(error);
    else this.#resolveReady?.();
    this.#resolveReady = null;
    this.#rejectReady = null;
    this.#sharedMemorySync?.reject(error);
    this.#sharedMemorySync = null;
    for (const pending of this.#pending.values()) {
      if (pending.timer !== null) globalThis.clearTimeout(pending.timer);
      pending.reject(error);
    }
    this.#pending.clear();
    if (failure && !this.#failureNotified) {
      this.#failureNotified = true;
      try {
        this.#onFailure?.(error);
      } catch (callbackError) {
        try {
          console.error("worker failure callback failed", callbackError);
        } catch {
          // Observer failures must not affect transport cleanup.
        }
      }
    }
  }

  private ensureAvailable(): void {
    if (this.#disposed) throw new Error("worker transport disposed");
    if (this.#failure) throw this.#failure;
  }

  private fail(error: Error): void {
    if (this.#disposed || this.#failure) return;
    this.#failure = error;
    this.terminate(error, true);
  }

  private clearReadyTimer(): void {
    if (this.#readyTimer === null) return;
    globalThis.clearTimeout(this.#readyTimer);
    this.#readyTimer = null;
  }
}

function isCompileProgressMessage(value: unknown): value is {
  type: "compileProgress";
  id: number;
  phase: string;
  completed: number;
  total: number;
  retainedSourceBytes: bigint;
  instructionCount: number;
} {
  return (
    typeof value === "object" &&
    value !== null &&
    "type" in value &&
    value.type === "compileProgress" &&
    "id" in value &&
    Number.isSafeInteger(value.id) &&
    "phase" in value &&
    typeof value.phase === "string" &&
    "completed" in value &&
    Number.isSafeInteger(value.completed) &&
    "total" in value &&
    Number.isSafeInteger(value.total) &&
    "retainedSourceBytes" in value &&
    typeof value.retainedSourceBytes === "bigint" &&
    "instructionCount" in value &&
    Number.isSafeInteger(value.instructionCount)
  );
}

interface WorkerBootstrapRequest {
  readonly type: "workerBootstrapRequest";
  readonly protocol?: unknown;
}

function isWorkerBootstrapRequest(value: unknown): value is WorkerBootstrapRequest {
  return typeof value === "object" && value !== null && "type" in value
    && value.type === "workerBootstrapRequest";
}

function readBootstrapWasm(): ArrayBuffer {
  const document = globalThis.document;
  const asset = document?.getElementById("brera-wasm");
  if (!asset || typeof asset !== "object" || !("type" in asset)
    || asset.type !== "application/octet-stream") {
    throw new Error("Brera WASM bootstrap asset is missing");
  }
  const cached = bootstrapAssets.get(asset);
  if (cached) return cached.slice().buffer;
  const encoded = asset.textContent?.replace(/\s+/gu, "") ?? "";
  if (!encoded || encoded.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/u.test(encoded)) {
    throw new Error("Brera WASM bootstrap asset is malformed");
  }
  const padding = encoded.endsWith("==") ? 2 : encoded.endsWith("=") ? 1 : 0;
  const size = encoded.length / 4 * 3 - padding;
  if (!Number.isSafeInteger(size) || size <= 0 || size > MAX_BOOTSTRAP_WASM_BYTES) {
    throw new Error("Brera WASM bootstrap asset exceeds the size limit");
  }
  const decode = (Uint8Array as typeof Uint8Array & { fromBase64?: (value: string) => Uint8Array }).fromBase64;
  let output: Uint8Array;
  if (decode) {
    output = decode(encoded);
  } else {
    const binary = atob(encoded);
    output = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) output[index] = binary.charCodeAt(index);
  }
  bootstrapAssets.set(asset, output);
  return output.slice().buffer;
}

interface SharedMemorySyncMessage {
  readonly type: "sharedMemorySync";
  readonly revision: number;
  readonly entries: readonly SharedMemoryDescriptor[];
}

interface SharedMemoryChangeMessage {
  readonly type: "sharedMemoryChange";
  readonly change: SharedMemoryChange;
}

function isSharedMemorySyncedMessage(value: unknown): value is {
  readonly type: "sharedMemorySynced";
  readonly revision: number;
  readonly error?: string;
} {
  return (
    typeof value === "object" &&
    value !== null &&
    "type" in value &&
    value.type === "sharedMemorySynced" &&
    "revision" in value &&
    Number.isSafeInteger(value.revision) &&
    (!("error" in value) || typeof value.error === "string")
  );
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function timeoutOption(value: number | undefined, fallback: number, name: string): number {
  const timeout = value ?? fallback;
  if (!Number.isFinite(timeout) || timeout < 0) {
    throw new Error(`${name} must be a non-negative finite number`);
  }
  return timeout;
}
