import { ConsoleModel, type ConsoleSnapshot } from "./console-model.js";
import { MAX_CONSOLE_OPEN_TEXT } from "./console-limits.js";
import { Sha256, digestHex } from "./sha256.js";
import type { QuickPrompt } from "./continuation.js";
import type { MouseInputSubmission } from "./controller.js";
import type { PrimitiveInput } from "./input-state.js";
import type { RuntimeHostAdapter } from "./runtime-host-adapter.js";
import { decodePacket, encodePacket, encodePacketChunks, isHostResponse, PROTOCOL_VERSION } from "./protocol.js";
import { abortableHostWait, schedulerYield } from "./runtime-helpers.js";
import type { DebugBreakpoint, VmEvent } from "./protocol.js";
import type { HostRequest, HostResponse } from "./protocol.js";
import { decodeRuntimeSnapshot, isAsyncSnapshot, RUNTIME_SNAPSHOT_KIND, RUNTIME_SNAPSHOT_VERSION, type RuntimeSnapshotAsync } from "./runtime-snapshot.js";
import { replaceMemoryWriteOverlay } from "./project-memory-overlay.js";
import { replayHostExchange, replayOutput } from "./replay-projection.js";
import type { ResourceMemoryOverlay, ResourceOverlayMask } from "./provider-internals.js";

export function runtimeReplayDigest(data: Uint8Array, includeTimePoint = true): Promise<string> {
  let snapshot: unknown;
  try { snapshot = decodePacket(data); } catch { return digest(data); }
  if (isRecord(snapshot) && snapshot.kind === RUNTIME_SNAPSHOT_KIND && snapshot.version === RUNTIME_SNAPSHOT_VERSION) {
    const timed = typeof snapshot.inputTimeoutRemaining === "number";
    if (!includeTimePoint) {
      const { timePoint: _timePoint, ...previous } = snapshot;
      return digest(encodePacket(timed ? { ...previous, inputTimeoutRemaining: 0 } : previous));
    }
    if (timed) return digest(encodePacket({ ...snapshot, inputTimeoutRemaining: 0 }));
  }
  return digest(data);
}

export interface ReplayStep {
  generation: string;
  kind: string;
  input: ReplayInput;
  nextGeneration: string;
  nextKind: string;
  outputDigest: string;
  consoleDigest: string;
  runtimeDigest: string;
  hostDigest: string;
  hostResponses: ReplayHostResponse[];
  ruleLengths?: number[];
  asyncState: RuntimeSnapshotAsync | null;
  sharedMemoryNextHandle: number | null;
  outcome: ReplayOutcome;
}

export type ReplayOutcome =
  | { type: "needInput"; generation: string; kind: string }
  | { type: "debugPause"; reason: string; function: string; source: number; line: number }
  | { type: "halt"; result: string }
  | { type: "fault"; code: string };

export interface ReplayHostResponse {
  kind: HostRequest["kind"];
  response: HostResponse;
}

export type ReplayInput = (
  | { type: "value"; value: string; echo?: boolean; messageSkip?: boolean; clearDraft?: boolean }
  | { type: "mouse"; value: string; mouse: MouseInputSubmission }
  | { type: "primitive"; value: PrimitiveInput }
  | { type: "hotkey"; value: number }
  | { type: "timeout" }
  | { type: "macroSkipClear" }
) & { countdown?: string; hostLine?: string };

export const MAX_REPLAY_HOST_LINE_LENGTH = 1_048_576;
export const REPLAY_VERSION = 1;

export interface ReplayDocument {
  kind: "brera-replay";
  version: typeof REPLAY_VERSION;
  protocolVersion: number;
  fingerprint: string;
  startedAt: string;
  runtime: Uint8Array;
  sharedMemoryNextHandle: number;
  console: ConsoleSnapshot;
  steps: ReplayStep[];
  breakpoints: DebugBreakpoint[];
  prompt?: QuickPrompt | undefined;
}

export interface ReplayDecodeLimits {
  readonly compressedBytes: number;
  readonly inflatedBytes: number;
}

export interface CancellableWaiter<T> {
  readonly promise: Promise<T>;
  reset(timeoutMs: number): void;
  resolve(value: T): void;
  cancel(error?: Error): void;
}

export class ReplayCancellationError extends Error {
  constructor(message = "replay wait cancelled") {
    super(message);
    this.name = "ReplayCancellationError";
  }
}

export interface ReplayMemoryOverlay {
  readonly files: Map<string, { path: string; data: Uint8Array }>;
  readonly deleted: Set<string>;
}

export interface ReplayMemoryOverlaySnapshot {
  readonly files: readonly [string, { path: string; data: Uint8Array }][];
  readonly deleted: readonly string[];
}

export function snapshotReplayMemoryOverlay(
  overlay: ReplayMemoryOverlay | null,
): ReplayMemoryOverlaySnapshot | null {
  if (!overlay) return null;
  return {
    files: [...overlay.files].map(([key, file]) => [
      key,
      { path: file.path, data: file.data.slice() },
    ]),
    deleted: [...overlay.deleted],
  };
}

export function restoreReplayMemoryOverlay(
  overlay: ReplayMemoryOverlay | null,
  snapshot: ReplayMemoryOverlaySnapshot | null,
): void {
  if (!overlay || !snapshot) return;
  replaceMemoryWriteOverlay(overlay, new Map(snapshot.files), new Set(snapshot.deleted));
}

export function createCancellableWaiter<T>(
  timeoutMs: number,
  message: string,
  onSettle?: () => void,
  maxTimeoutMs = timeoutMs,
): CancellableWaiter<T> {
  let resolvePromise!: (value: T) => void;
  let rejectPromise!: (error: Error) => void;
  let active = true;
  let deadline = 0;
  let timeout: ReturnType<typeof setTimeout> | undefined;
  if (!Number.isFinite(maxTimeoutMs) || maxTimeoutMs < timeoutMs) throw new Error("invalid replay wait limit");
  const maxDeadline = performance.now() + maxTimeoutMs;
  const promise = new Promise<T>((resolve, reject) => {
    resolvePromise = resolve;
    rejectPromise = reject;
  });
  const tick = (): void => {
    if (!active) return;
    const remaining = deadline - performance.now();
    if (remaining > 0) {
      timeout = setTimeout(tick, Math.min(remaining, 0x7fff_ffff));
      return;
    }
    active = false;
    onSettle?.();
    rejectPromise(new Error(message));
  };
  const reset = (duration: number): void => {
    if (!active) return;
    if (!Number.isFinite(duration) || duration < 0) throw new Error("invalid replay wait timeout");
    if (timeout !== undefined) clearTimeout(timeout);
    deadline = Math.min(performance.now() + duration, maxDeadline);
    timeout = setTimeout(tick, Math.min(Math.max(0, deadline - performance.now()), 0x7fff_ffff));
  };
  reset(timeoutMs);
  return {
    promise,
    reset,
    resolve(value) {
      if (!active) return;
      active = false;
      clearTimeout(timeout);
      onSettle?.();
      resolvePromise(value);
    },
    cancel(error = new ReplayCancellationError()) {
      if (!active) return;
      active = false;
      clearTimeout(timeout);
      onSettle?.();
      rejectPromise(error);
    },
  };
}

export async function runReplayTransaction<T>(
  snapshot: () => Promise<T>,
  replay: () => Promise<void>,
  restore: (previous: T) => Promise<void>,
): Promise<void> {
  const previous = await snapshot();
  try {
    await replay();
  } catch (error) {
    try {
      await restore(previous);
    } catch (rollbackError) {
      throw new AggregateError(
        [error, rollbackError],
        "replay failed and could not restore the active session",
      );
    }
    throw error;
  }
}

interface ReplayGraphicsTransaction {
  rollback(): void;
  commit(): void;
}

export class ReplayGraphicsBackup {
  private clientBackground: ReplayGraphicsTransaction | null = null;
  private graphics: ReplayGraphicsTransaction | null = null;
  private backgrounds: ReplayGraphicsTransaction | null = null;

  async capture(adapter: RuntimeHostAdapter, signal: AbortSignal, assertCurrent: () => void): Promise<void> {
    this.clientBackground = adapter.clientBackground?.beginReplay() ?? null;
    this.graphics = await adapter.host.beginReplayGraphics();
    assertCurrent();
    this.backgrounds = await adapter.backgrounds?.beginReplay(signal) ?? null;
  }

  rollbackSetup(error: unknown): never {
    const failures: unknown[] = [];
    for (const key of ["backgrounds", "graphics", "clientBackground"] as const) {
      const transaction = this[key];
      this[key] = null;
      if (!transaction) continue;
      try { transaction.rollback(); } catch (failure) { failures.push(failure); }
      try { transaction.commit(); } catch (failure) { failures.push(failure); }
    }
    if (failures.length) throw new AggregateError([error, ...failures], "replay setup failed and could not restore graphics");
    throw error;
  }

  rollback(): void {
    this.apply("rollback");
  }

  commit(): void {
    this.apply("commit");
  }

  private apply(action: "rollback" | "commit"): void {
    const failures: unknown[] = [];
    for (const key of ["graphics", "backgrounds", "clientBackground"] as const) {
      const transaction = this[key];
      if (action === "commit") this[key] = null;
      try { transaction?.[action](); } catch (error) { failures.push(error); }
    }
    if (failures.length === 1) throw failures[0];
    if (failures.length > 1) throw new AggregateError(failures, `replay graphics ${action} failed`);
  }
}

export const DEFAULT_REPLAY_DECODE_LIMITS: ReplayDecodeLimits = Object.freeze({
  compressedBytes: 256 * 1024 * 1024,
  inflatedBytes: 256 * 1024 * 1024,
});

interface PendingStep {
  generation: string;
  kind: string;
  input: ReplayInput;
  trace: ReplayTrace;
  hostResponses: ReplayHostResponse[];
  ruleLengths?: number[];
  bytes: number;
  inputBytes: number;
}

export class ReplayTrace {
  readonly #output = new Sha256();
  readonly #host = new Sha256();

  async output(ops: Extract<VmEvent, { type: "outputBatch" }>["ops"], signal?: AbortSignal): Promise<void> {
    let deadline = performance.now() + 8;
    for (const op of ops) {
      signal?.throwIfAborted();
      const projected = replayOutput(op);
      if (replayPendingBytes(projected, 64 * 1024) <= 64 * 1024) {
        this.#output.update(encodePacket(projected));
      } else {
        for await (const chunk of encodePacketChunks(projected, signal)) this.#output.update(chunk);
      }
      if (performance.now() >= deadline) {
        await schedulerYield();
        deadline = performance.now() + 8;
      }
    }
  }

  async host(request: HostRequest, response: HostResponse, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    for await (const chunk of encodePacketChunks(replayHostExchange(request, response), signal, { snapshot: false })) {
      this.#host.update(chunk);
    }
  }

  outputDigest(): string {
    return digestHex(this.#output.digest());
  }

  hostDigest(): string {
    return digestHex(this.#host.digest());
  }
}

interface RecordingState {
  readonly document: ReplayDocument;
  resourceMask: ResourceOverlayMask | undefined;
  readonly refreshResources: RefreshReplayResources | undefined;
  resourceCheck: Promise<ReplayResourceBase | null> | null;
  readonly abort: AbortController;
  pending: PendingStep | null;
  chain: Promise<void>;
  readonly rolling: boolean;
  readonly boundaries: { runtime: Uint8Array; console: ConsoleSnapshot; sharedMemoryNextHandle: number; prompt: QuickPrompt | undefined; bytes: number; consoleBytes: number }[];
  readonly stepBytes: number[];
  boundaryBytes: number;
  baseConsoleBytes: number;
  rollingBytes: number;
  inFlightBytes: number;
  inFlightBoundaries: number;
  rebasePending: string | null;
  sealed: boolean;
  failure: Error | null;
  pendingFailure: Error | null;
  revision: number;
  stopping: boolean;
}

interface ReplayResourceBase {
  readonly fingerprint: string;
  readonly overlay: ResourceMemoryOverlay;
}

type RefreshReplayResources = (signal: AbortSignal) => Promise<ReplayResourceBase | null> | null;

function snapshotResourceMask(overlay: ResourceMemoryOverlay | undefined): ResourceOverlayMask | undefined {
  return overlay && { shadows: new Set(overlay.files.keys()), deleted: new Set(overlay.deleted) };
}

type ReplayBoundaryValue<T> = T | (() => T);

interface ReplayBoundaryDigests {
  console?: Promise<string>;
  runtime?: Promise<string>;
}

async function buildReplayStep(
  pending: PendingStep,
  outcome: ReplayOutcome,
  runtimeBytes: Uint8Array,
  consoleStateValue: unknown,
  sharedMemoryNextHandle: number,
  digests: ReplayBoundaryDigests,
): Promise<ReplayStep> {
  return {
    generation: pending.generation,
    kind: pending.kind,
    input: pending.input,
    nextGeneration: outcome.type === "needInput" ? outcome.generation : "",
    nextKind: outcome.type === "needInput" ? outcome.kind : "",
    outputDigest: pending.trace.outputDigest(),
    consoleDigest: await (digests.console ??= digest(encodePacket(consoleStateValue))),
    runtimeDigest: await (digests.runtime ??= runtimeReplayDigest(runtimeBytes)),
    hostDigest: pending.trace.hostDigest(),
    hostResponses: pending.hostResponses,
    ...(pending.ruleLengths && { ruleLengths: pending.ruleLengths }),
    asyncState: pending.hostResponses.some(({ kind }) => kind === "asyncStart" || kind === "asyncRelease")
      ? decodeRuntimeSnapshot(runtimeBytes).async : null,
    sharedMemoryNextHandle: pending.hostResponses.some(({ kind }) => kind === "sharedMemoryAllocate")
      ? requireReplaySharedMemoryHandle(sharedMemoryNextHandle) : null,
    outcome,
  };
}

function resolveReplayBoundaryValue<T>(value: ReplayBoundaryValue<T>): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

function captureReplayConsole(console: ReplayBoundaryValue<ConsoleSnapshot>): ConsoleSnapshot {
  // Capture callbacks return a detached model snapshot.
  return typeof console === "function" ? console() : structuredClone(console);
}

function sameConsoleValue(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true;
  if (!left || !right || typeof left !== "object" || typeof right !== "object") return false;
  if (Array.isArray(left) || Array.isArray(right)) {
    return Array.isArray(left) && Array.isArray(right) && left.length === right.length &&
      left.every((item, i) => sameConsoleValue(item, right[i]));
  }
  const a = left as Record<string, unknown>;
  const b = right as Record<string, unknown>;
  const keys = Object.keys(a);
  const prior = Object.keys(b);
  return keys.length === prior.length && keys.every((key, i) => key === prior[i] && sameConsoleValue(a[key], b[key]));
}

function shareConsoleHistory(console: ConsoleSnapshot, previous: ConsoleSnapshot): ConsoleSnapshot {
  const previousRows = new Map(previous.history.map((line) => [line.id, line]));
  const pending = new Set(console.pendingChoices);
  const history = console.history.map((line) => {
    const prior = previousRows.get(line.id);
    return prior && !line.segments.some((segment) => pending.has(segment)) && sameConsoleValue(line, prior) ? prior : line;
  });
  return { ...console, history };
}

export interface ReplayBoundary<TConsole, TConsoleState, TRuntime> {
  readonly digests: ReplayBoundaryDigests;
  readonly console: () => TConsole;
  readonly consoleState: () => TConsoleState;
  readonly runtime: (signal?: AbortSignal) => Promise<TRuntime>;
}

export function createReplayBoundary<TConsole, TConsoleState, TRuntime>(
  captureConsole: () => TConsole,
  captureConsoleState: () => TConsoleState,
  captureRuntime: (signal?: AbortSignal) => Promise<TRuntime>,
): ReplayBoundary<TConsole, TConsoleState, TRuntime> {
  let consoleValue: TConsole | undefined;
  let consoleStateValue: TConsoleState | undefined;
  let runtimeValue: Promise<TRuntime> | undefined;
  let runtimeAbort: AbortController | undefined;
  let runtimeSettled = false;
  let runtimeWaiters = 0;
  let hasConsole = false;
  let hasConsoleState = false;
  let hasRuntime = false;
  return {
    digests: {},
    console: () => {
      if (!hasConsole) {
        consoleValue = captureConsole();
        hasConsole = true;
      }
      return consoleValue as TConsole;
    },
    consoleState: () => {
      if (!hasConsoleState) {
        consoleStateValue = captureConsoleState();
        hasConsoleState = true;
      }
      return consoleStateValue as TConsoleState;
    },
    runtime: (signal) => {
      signal?.throwIfAborted();
      if (!hasRuntime) {
        runtimeAbort = new AbortController();
        runtimeValue = captureRuntime(runtimeAbort.signal);
        hasRuntime = true;
        void runtimeValue.then(() => { runtimeSettled = true; }, () => { runtimeSettled = true; });
      }
      runtimeWaiters += 1;
      return abortableHostWait(runtimeValue as Promise<TRuntime>, signal).finally(() => {
        runtimeWaiters -= 1;
        if (runtimeWaiters === 0 && !runtimeSettled) runtimeAbort?.abort();
      });
    },
  };
}

export interface ReplayIdentity<TBundle> {
  readonly bundle: TBundle;
  readonly fingerprint: string;
  readonly epoch: number;
}

export class ReplayIdentityStore<TBundle> {
  #current: ReplayIdentity<TBundle> | null = null;

  get current(): ReplayIdentity<TBundle> | null {
    return this.#current;
  }

  set(
    bundle: TBundle,
    fingerprint: string,
    epoch: number,
  ): ReplayIdentity<TBundle> {
    const identity = Object.freeze({ bundle, fingerprint, epoch });
    this.#current = identity;
    return identity;
  }

  clear(): void {
    this.#current = null;
  }

}

function replayRecordingError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

export class ReplayRecorder {
  readonly #maxSteps: number;
  readonly #maxBytes: number;
  readonly #limits: ReplayDecodeLimits;
  readonly #manualLimit: number;
  #recording: RecordingState | null = null;

  constructor(maxSteps = 64, maxBytes = 256 * 1024 * 1024, limits = DEFAULT_REPLAY_DECODE_LIMITS) {
    if (!Number.isSafeInteger(maxSteps) || maxSteps < 1) throw new Error("invalid replay step limit");
    if (!Number.isSafeInteger(maxBytes) || maxBytes < 1) throw new Error("invalid replay byte limit");
    assertReplayByteLimit(limits.compressedBytes);
    assertReplayByteLimit(limits.inflatedBytes);
    if (limits.compressedBytes > DEFAULT_REPLAY_DECODE_LIMITS.compressedBytes ||
      limits.inflatedBytes > DEFAULT_REPLAY_DECODE_LIMITS.inflatedBytes) {
      throw new Error("replay recording limit exceeds the supported file limit");
    }
    this.#maxSteps = maxSteps;
    this.#maxBytes = maxBytes;
    this.#limits = { ...limits };
    this.#manualLimit = replayAdmissionLimit(limits);
  }

  get recording(): boolean {
    return this.#recording !== null;
  }

  get resourceMask(): ResourceOverlayMask | undefined {
    return this.#recording?.resourceMask;
  }

  get fingerprint(): string | undefined {
    return this.#recording?.document.fingerprint;
  }

  get checkingResources(): boolean {
    return Boolean(this.#recording?.resourceCheck);
  }

  get stepCount(): number {
    return this.#recording?.document.steps.length ?? 0;
  }

  get byteLength(): number {
    const recording = this.#recording;
    return recording ? recording.rollingBytes + recording.inFlightBytes + (recording.pending?.bytes ?? 0) : 0;
  }

  get failure(): Error | null {
    return this.#recording?.failure ?? this.#recording?.pendingFailure ?? null;
  }

  get terminalReached(): boolean {
    return this.#recording?.sealed ?? false;
  }

  async settleBoundary(): Promise<void> {
    await this.#recording?.chain;
  }

  start(
    fingerprint: string,
    runtime: Uint8Array,
    console: ConsoleSnapshot,
    rolling = false,
    breakpoints: readonly DebugBreakpoint[] = [],
    sharedMemoryNextHandle = 1,
    resourceOverlay?: ResourceMemoryOverlay,
    refreshResources?: RefreshReplayResources,
    prompt?: QuickPrompt,
  ): void {
    const document: ReplayDocument = {
      kind: "brera-replay",
      version: REPLAY_VERSION,
      protocolVersion: PROTOCOL_VERSION,
      fingerprint,
      startedAt: new Date().toISOString(),
      runtime: runtime.slice(),
      sharedMemoryNextHandle: requireReplaySharedMemoryHandle(sharedMemoryNextHandle),
      ...(prompt ? { prompt: structuredClone(prompt) } : {}),
      console: structuredClone(console),
      steps: [],
      breakpoints: breakpoints.map((breakpoint) => ({ ...breakpoint })),
    };
    const baseConsoleBytes = encodePacket(document.console).byteLength;
    const bytes = replayDocumentByteLength(document, baseConsoleBytes);
    if (!rolling && bytes > this.#manualLimit) throw new Error("replay starting state exceeds the file size limit");
    if (this.#recording && !this.#recording.stopping) this.#recording.abort.abort();
    this.#recording = {
      document,
      resourceMask: snapshotResourceMask(resourceOverlay),
      refreshResources: rolling ? refreshResources : undefined,
      resourceCheck: null,
      abort: new AbortController(),
      pending: null,
      chain: Promise.resolve(),
      rolling,
      boundaries: [],
      stepBytes: [],
      boundaryBytes: 0,
      baseConsoleBytes,
      rollingBytes: bytes,
      inFlightBytes: 0,
      inFlightBoundaries: 0,
      rebasePending: null,
      sealed: false,
      failure: null,
      pendingFailure: null,
      revision: 0,
      stopping: false,
    };
  }

  input(generation: bigint | number, kind: string, input: ReplayInput): void {
    const recording = this.#recording;
    if (!recording || recording.sealed || recording.rebasePending !== null) return;
    if (recording.resourceCheck) {
      this.cancel();
      return;
    }
    if (recording.pending) {
      if (recording.pending.input.type === "primitive" && input.type !== "primitive") {
        recording.pending.bytes -= recording.pending.inputBytes;
        const bytes = this.reservePending(recording, recording.pending, input);
        if (bytes === null) return;
        recording.pending.inputBytes = bytes;
        recording.pending.input = structuredClone(input);
        recording.revision += 1;
      }
      return;
    }
    const pending: PendingStep = { generation: String(generation), kind, input, trace: new ReplayTrace(), hostResponses: [], bytes: 0, inputBytes: 0 };
    recording.pending = pending;
    recording.revision += 1;
    const bytes = this.reservePending(recording, pending, input);
    if (bytes === null) return;
    pending.inputBytes = bytes;
    pending.input = structuredClone(input);
  }

  timeout(generation: bigint | number, kind: string): void {
    const recording = this.#recording;
    if (!recording || recording.sealed || recording.pending || recording.rebasePending !== null) return;
    this.input(generation, kind, { type: "timeout" });
  }

  control(
    generation: bigint | number,
    kind: string,
    input: Extract<ReplayInput, { type: "macroSkipClear" }>,
    console: ConsoleSnapshot,
    runtime: Uint8Array,
    consoleState?: unknown,
    sharedMemoryNextHandle = 1,
    digests: ReplayBoundaryDigests = {},
    prompt?: QuickPrompt,
  ): boolean {
    const recording = this.#recording;
    if (!recording || recording.sealed || recording.pending || recording.rebasePending !== null) return false;
    const nextGeneration = String(generation);
    recording.revision += 1;
    const consoleSnapshot = structuredClone(console);
    const runtimeBytes = runtime.slice();
    const consoleStateValue = structuredClone(consoleState ?? consoleSnapshot);
    recording.inFlightBoundaries += 1;
    const work = recording.chain.then(async () => {
      if (!this.owns(recording) || recording.failure) return;
      const emptyDigest = new ReplayTrace().outputDigest();
      const step: ReplayStep = {
        generation: nextGeneration,
        kind,
        input: structuredClone(input),
        nextGeneration,
        nextKind: kind,
        outputDigest: emptyDigest,
        consoleDigest: await (digests.console ??= digest(encodePacket(consoleStateValue))),
        runtimeDigest: await (digests.runtime ??= runtimeReplayDigest(runtimeBytes)),
        hostDigest: emptyDigest,
        hostResponses: [],
        asyncState: null,
        sharedMemoryNextHandle: null,
        outcome: { type: "needInput", generation: nextGeneration, kind },
      };
      if (!this.owns(recording) || recording.failure) return;
      await this.appendStep(recording, step, runtimeBytes, consoleSnapshot, sharedMemoryNextHandle, prompt);
    });
    recording.chain = abortableHostWait(work, recording.abort.signal).catch((error) => {
      recording.failure = replayRecordingError(error);
      recording.sealed = true;
    }).finally(() => {
      recording.inFlightBoundaries -= 1;
    });
    return true;
  }

  async event(event: VmEvent): Promise<void> {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (event.type !== "outputBatch" || !recording || !pending || recording.sealed) return;
    try {
      await pending.trace.output(event.ops, recording.abort.signal);
      recording.revision += 1;
    } catch (error) {
      if (recording.abort.signal.aborted || !this.owns(recording)) return;
      const failure = replayRecordingError(error);
      recording.pending = null;
      recording.sealed = true;
      recording.pendingFailure = failure;
      recording.chain = recording.chain.then(() => {
        recording.failure ??= failure;
        recording.pendingFailure = null;
      });
      recording.revision += 1;
    }
  }

  async host(request: HostRequest, response: HostResponse): Promise<void> {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (!recording || !pending || recording.sealed) return;
    if (isNondeterministicHost(request.kind) || request.kind === "textBox" && request.command === "get") {
      const entry: ReplayHostResponse = { kind: request.kind, response };
      if (this.reservePending(recording, pending, entry) === null) return;
      pending.hostResponses.push(structuredClone(entry));
    }
    try {
      await pending.trace.host(request, response, recording.abort.signal);
      recording.revision += 1;
    } catch (error) {
      if (recording.abort.signal.aborted || !this.owns(recording)) return;
      const failure = replayRecordingError(error);
      recording.pending = null;
      recording.sealed = true;
      recording.pendingFailure = failure;
      recording.chain = recording.chain.then(() => {
        recording.failure ??= failure;
        recording.pendingFailure = null;
      });
      recording.revision += 1;
    }
  }

  rule(length: number): void {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (!recording || recording.sealed || !pending) return;
    if (this.reservePending(recording, pending, length) === null) return;
    (pending.ruleLengths ??= []).push(length);
    recording.revision += 1;
  }

  hostLine(value: string): void {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (!recording || recording.sealed || !pending) return;
    if (value.length > MAX_REPLAY_HOST_LINE_LENGTH) {
      recording.revision += 1;
      recording.failure = new Error("replay host line is too long");
      recording.sealed = true;
      recording.pending = null;
      return;
    }
    const input = pending.input;
    if (input.hostLine === undefined) {
      const bytes = this.reservePending(recording, pending, value);
      if (bytes === null) return;
      pending.inputBytes += bytes;
      input.hostLine = value;
      recording.revision += 1;
      return;
    }
    if (input.hostLine === value) return;
    recording.revision += 1;
    recording.failure = new Error("replay host line changed during an input");
    recording.sealed = true;
    recording.pending = null;
  }

  checkpoint(
    generation: bigint | number,
    kind: string,
    console: ReplayBoundaryValue<ConsoleSnapshot>,
    runtime: (signal?: AbortSignal) => Promise<Uint8Array>,
    consoleState?: ReplayBoundaryValue<unknown>,
    sharedMemoryNextHandle = 1,
    digests: ReplayBoundaryDigests = {},
    prompt?: QuickPrompt,
  ): void {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (!recording || recording.sealed) return;
    recording.revision += 1;
    if (recording.rebasePending !== null) {
      const droppedGeneration = recording.rebasePending;
      recording.rebasePending = null;
      if (droppedGeneration === String(generation)) return;
      const consoleSnapshot = captureReplayConsole(console);
      const boundary = abortableHostWait(runtime(recording.abort.signal), recording.abort.signal);
      void boundary.catch(() => undefined);
      const check = this.beginResourceCheck(recording);
      recording.inFlightBoundaries += 1;
      const work = recording.chain.then(async () => {
        if (!this.owns(recording) || recording.failure) return;
        const runtimeBytes = await boundary;
        const resources = check && await check;
        if (!this.owns(recording) || recording.failure) return;
        this.replaceBase(recording, runtimeBytes, consoleSnapshot, sharedMemoryNextHandle, resources, prompt);
      });
      recording.chain = abortableHostWait(work, recording.abort.signal).catch((error) => {
        recording.failure = replayRecordingError(error);
        recording.sealed = true;
      }).finally(() => {
        if (recording.resourceCheck === check) recording.resourceCheck = null;
        recording.inFlightBoundaries -= 1;
      });
      return;
    }
    if (!pending) return;
    recording.pending = null;
    // Rejected submissions republish the same input wait.
    if (pending.generation === String(generation)) return;
    const consoleSnapshot = captureReplayConsole(console);
    const consoleStateValue = consoleState === undefined
      ? consoleSnapshot
      : resolveReplayBoundaryValue(consoleState);
    const boundary = abortableHostWait(runtime(recording.abort.signal), recording.abort.signal);
    void boundary.catch(() => undefined);
    const check = this.beginResourceCheck(recording);
    recording.inFlightBoundaries += 1;
    recording.inFlightBytes += pending.bytes;
    const work = recording.chain.then(async () => {
      if (!this.owns(recording) || recording.failure) return;
      const runtimeBytes = await boundary;
      const resources = check && await check;
      if (!this.owns(recording) || recording.failure) return;
      if (resources && resources.fingerprint !== recording.document.fingerprint) {
        this.replaceBase(recording, runtimeBytes, consoleSnapshot, sharedMemoryNextHandle, resources, prompt);
        return;
      }
      const step = await buildReplayStep(pending, { type: "needInput", generation: String(generation), kind }, runtimeBytes, consoleStateValue, sharedMemoryNextHandle, digests);
      if (!this.owns(recording) || recording.failure) return;
      await this.appendStep(recording, step, runtimeBytes, consoleSnapshot, sharedMemoryNextHandle, prompt);
    });
    recording.chain = abortableHostWait(work, recording.abort.signal).catch((error) => {
      recording.failure = replayRecordingError(error);
      recording.sealed = true;
    }).finally(() => {
      if (recording.resourceCheck === check) recording.resourceCheck = null;
      recording.inFlightBoundaries -= 1;
      recording.inFlightBytes -= pending.bytes;
    });
  }

  terminal(
    event: Extract<VmEvent, { type: "debugPause" | "halt" | "fault" }>,
    console: ReplayBoundaryValue<ConsoleSnapshot>,
    runtime: (signal?: AbortSignal) => Promise<Uint8Array>,
    consoleState?: ReplayBoundaryValue<unknown>,
    sharedMemoryNextHandle = 1,
    digests: ReplayBoundaryDigests = {},
    prompt?: QuickPrompt,
  ): void {
    const recording = this.#recording;
    const pending = recording?.pending;
    if (!recording || recording.sealed) return;
    recording.revision += 1;
    if (recording.rebasePending !== null) {
      recording.rebasePending = null;
      recording.sealed = true;
      return;
    }
    if (!pending) return;
    recording.sealed = true;
    recording.pending = null;
    const consoleSnapshot = captureReplayConsole(console);
    const consoleStateValue = consoleState === undefined
      ? consoleSnapshot
      : resolveReplayBoundaryValue(consoleState);
    const boundary = abortableHostWait(runtime(recording.abort.signal), recording.abort.signal);
    void boundary.catch(() => undefined);
    recording.inFlightBoundaries += 1;
    recording.inFlightBytes += pending.bytes;
    const work = recording.chain.then(async () => {
      if (!this.owns(recording) || recording.failure) return;
      const runtimeBytes = await boundary;
      if (this.#recording !== recording || recording.failure) return;
      const step = await buildReplayStep(pending, replayOutcome(event), runtimeBytes, consoleStateValue, sharedMemoryNextHandle, digests);
      if (this.#recording !== recording || recording.failure) return;
      await this.appendStep(recording, step, runtimeBytes, consoleSnapshot, sharedMemoryNextHandle, prompt);
    });
    recording.chain = abortableHostWait(work, recording.abort.signal).catch((error) => {
      recording.failure = replayRecordingError(error);
      recording.sealed = true;
    }).finally(() => {
      recording.inFlightBoundaries -= 1;
      recording.inFlightBytes -= pending.bytes;
    });
  }

  async stop(): Promise<ReplayDocument> {
    const recording = this.#recording;
    if (!recording) throw new Error("replay recording is not active");
    recording.stopping = true;
    try {
      await recording.chain;
      if (recording.failure) throw recording.failure;
    } finally {
      if (this.#recording === recording) this.#recording = null;
    }
    return structuredClone(recording.document);
  }

  async snapshot(): Promise<ReplayDocument> {
    const recording = this.#recording;
    if (!recording) throw new Error("replay recording is not active");
    await recording.chain;
    if (recording.failure) throw recording.failure;
    return structuredClone(recording.document);
  }

  async prepareExport(
    signal?: AbortSignal,
    limits: ReplayDecodeLimits = this.#limits,
  ): Promise<{ data: Uint8Array; failure: Error | null; commit(): void }> {
    signal?.throwIfAborted();
    assertReplayByteLimit(limits.compressedBytes);
    assertReplayByteLimit(limits.inflatedBytes);
    if (limits.compressedBytes > this.#limits.compressedBytes || limits.inflatedBytes > this.#limits.inflatedBytes) {
      throw new Error("replay export limit exceeds the recording limit");
    }
    const recording = this.#recording;
    if (!recording) throw new Error("replay recording is not active");
    let chain: Promise<void>;
    do {
      chain = recording.chain;
      await abortableHostWait(chain, signal);
    } while (recording.chain !== chain);
    signal?.throwIfAborted();
    if (this.#recording !== recording) throw new ReplayCancellationError();
    if (recording.rolling && recording.failure) throw recording.failure;
    const failure = recording.failure ?? (recording.pending ? new Error("the current input has not completed") : null);
    const revision = recording.revision;
    const document = { ...recording.document, steps: recording.document.steps.slice() };
    const data = await encodeReplay(document, limits, signal, { snapshot: false });
    signal?.throwIfAborted();
    if (this.#recording !== recording || recording.revision !== revision) {
      throw new ReplayCancellationError("replay recording changed during export");
    }
    return { data, failure, commit: () => {
      signal?.throwIfAborted();
      if (this.#recording !== recording || recording.revision !== revision) {
        throw new ReplayCancellationError("replay recording changed during export");
      }
      this.#recording = null;
      recording.abort.abort();
    } };
  }

  cancel(): void {
    this.#recording?.abort.abort();
    this.#recording = null;
  }

  cancelPendingBoundary(): boolean {
    const recording = this.#recording;
    if (!recording || recording.inFlightBoundaries === 0 || recording.failure) return false;
    recording.failure = new ReplayCancellationError("replay recording stopped while capturing an input boundary");
    recording.sealed = true;
    recording.pending = null;
    recording.revision += 1;
    recording.abort.abort(recording.failure);
    return true;
  }

  private owns(recording: RecordingState): boolean {
    return this.#recording === recording || recording.stopping;
  }

  private beginResourceCheck(recording: RecordingState): Promise<ReplayResourceBase | null> | null {
    let check: Promise<ReplayResourceBase | null> | null;
    try {
      check = recording.refreshResources?.(recording.abort.signal) ?? null;
    } catch (error) {
      check = Promise.reject(error);
    }
    if (check) void check.catch(() => undefined);
    recording.resourceCheck = check;
    return check;
  }

  private replaceBase(
    recording: RecordingState,
    runtime: Uint8Array,
    console: ConsoleSnapshot,
    sharedMemoryNextHandle: number,
    resources?: ReplayResourceBase | null,
    prompt?: QuickPrompt,
  ): void {
    const next = {
      ...recording.document,
      fingerprint: resources?.fingerprint ?? recording.document.fingerprint,
      runtime: runtime.slice(),
      console,
      ...(prompt ? { prompt: structuredClone(prompt) } : {}),
      sharedMemoryNextHandle: requireReplaySharedMemoryHandle(sharedMemoryNextHandle),
      steps: [],
    };
    if (!prompt) delete next.prompt;
    const baseConsoleBytes = encodePacket(next.console).byteLength;
    const bytes = replayDocumentByteLength(next, baseConsoleBytes);
    if (!prompt) delete recording.document.prompt;
    Object.assign(recording.document, next);
    if (resources) recording.resourceMask = snapshotResourceMask(resources.overlay);
    recording.boundaries.length = 0;
    recording.stepBytes.length = 0;
    recording.boundaryBytes = 0;
    recording.baseConsoleBytes = baseConsoleBytes;
    recording.rollingBytes = bytes;
  }

  private async appendStep(recording: RecordingState, step: ReplayStep, runtime: Uint8Array, console: ConsoleSnapshot, sharedMemoryNextHandle: number, prompt?: QuickPrompt): Promise<void> {
    if (!recording.rolling) {
      const count = recording.document.steps.length;
      let bytes = recording.rollingBytes + packetArrayHeaderBytes(count + 1) - packetArrayHeaderBytes(count);
      for await (const chunk of encodePacketChunks(step, recording.abort.signal, { snapshot: false })) {
        if (!this.owns(recording) || recording.failure) return;
        bytes += chunk.byteLength;
        if (bytes > this.#manualLimit) {
          recording.failure = new Error("replay file size limit reached");
          recording.sealed = true;
          recording.pending = null;
          return;
        }
        if (chunk.byteLength >= 1024 * 1024) await schedulerYield();
      }
      if (!this.owns(recording) || recording.failure) return;
      recording.rollingBytes = bytes;
    }
    recording.document.steps.push(step);
    this.pushBoundary(recording, runtime, console, sharedMemoryNextHandle, prompt);
  }

  private reservePending(recording: RecordingState, pending: PendingStep, value: unknown): number | null {
    const bytes = replayPendingBytes(value, this.#maxBytes);
    if (!recording.rolling) {
      if (recording.inFlightBytes + pending.bytes + bytes > this.#maxBytes) {
        recording.revision += 1;
        recording.pending = null;
        recording.sealed = true;
        const failure = new Error("replay pending memory limit reached");
        recording.pendingFailure = failure;
        recording.chain = recording.chain.then(() => {
          recording.failure ??= failure;
          recording.pendingFailure = null;
        });
        return null;
      }
      pending.bytes += bytes;
      return bytes;
    }
    if (bytes <= this.#maxBytes) {
      this.trimBoundaries(recording, recording.inFlightBytes + pending.bytes + bytes);
    }
    if (recording.rollingBytes + recording.inFlightBytes + pending.bytes + bytes > this.#maxBytes) {
      recording.revision += 1;
      recording.pending = null;
      recording.rebasePending = pending.generation;
      return null;
    }
    pending.bytes += bytes;
    return bytes;
  }

  private trimBoundaries(recording: RecordingState, additional: number): void {
    while (recording.document.steps.length > this.#maxSteps || recording.rollingBytes + additional > this.#maxBytes) {
      if (recording.document.steps.length === 0) break;
      const next = recording.boundaries.shift();
      if (!next) break;
      const stepBytes = recording.stepBytes.shift();
      if (stepBytes === undefined) throw new Error("invalid replay boundary accounting");
      const count = recording.document.steps.length;
      recording.rollingBytes += packetBinaryBytes(next.runtime.byteLength) - packetBinaryBytes(recording.document.runtime.byteLength)
        + next.consoleBytes - recording.baseConsoleBytes
        + replayPromptBytes(next.prompt) - replayPromptBytes(recording.document.prompt)
        + encodePacket(next.sharedMemoryNextHandle).byteLength - encodePacket(recording.document.sharedMemoryNextHandle).byteLength
        - next.bytes - stepBytes + packetArrayHeaderBytes(count - 1) - packetArrayHeaderBytes(count);
      recording.boundaryBytes -= next.bytes;
      recording.document.steps.shift();
      if (next.prompt) recording.document.prompt = next.prompt;
      else delete recording.document.prompt;
      recording.document.runtime = next.runtime;
      recording.document.console = next.console;
      recording.baseConsoleBytes = next.consoleBytes;
      recording.document.sharedMemoryNextHandle = next.sharedMemoryNextHandle;
    }
  }

  private pushBoundary(
    recording: RecordingState,
    runtime: Uint8Array,
    console: ConsoleSnapshot,
    sharedMemoryNextHandle: number,
    prompt?: QuickPrompt,
  ): void {
    if (!recording.rolling) return;
    const consoleBytes = encodePacket(console).byteLength;
    const boundary = {
      runtime: runtime.slice(),
      console: shareConsoleHistory(console, recording.boundaries.at(-1)?.console ?? recording.document.console),
      sharedMemoryNextHandle: requireReplaySharedMemoryHandle(sharedMemoryNextHandle),
      prompt: prompt && structuredClone(prompt),
      bytes: runtime.byteLength + consoleBytes + 8 + (prompt ? encodePacket(prompt).byteLength : 0),
      consoleBytes,
    };
    const step = recording.document.steps.at(-1);
    if (!step) throw new Error("missing replay boundary step");
    const stepBytes = encodePacket(step).byteLength;
    const count = recording.document.steps.length;
    recording.stepBytes.push(stepBytes);
    recording.boundaries.push(boundary);
    recording.boundaryBytes += boundary.bytes;
    recording.rollingBytes += stepBytes + packetArrayHeaderBytes(count) - packetArrayHeaderBytes(count - 1) + boundary.bytes;
    this.trimBoundaries(recording, 0);
  }
}

function replayPromptBytes(prompt?: QuickPrompt): number {
  return prompt ? encodePacket({ prompt }).byteLength - encodePacket({}).byteLength : 0;
}

function packetArrayHeaderBytes(length: number): number {
  return length < 16 ? 1 : length < 0x1_0000 ? 3 : 5;
}

function packetBinaryBytes(length: number): number {
  return length + (length < 0x100 ? 2 : length < 0x1_0000 ? 3 : 5);
}

function replayPendingBytes(value: unknown, limit: number): number {
  let bytes = 0;
  const seen = new WeakSet<object>();
  const work: unknown[] = [value];
  const add = (size: number): boolean => {
    bytes += size;
    return bytes <= limit;
  };
  while (work.length) {
    const current = work.pop();
    if (typeof current === "string") {
      if (!add(24 + current.length * 2)) return Infinity;
    } else if (current === null || typeof current !== "object") {
      if (!add(16)) return Infinity;
    } else if (!seen.has(current)) {
      seen.add(current);
      if (!add(48)) return Infinity;
      if (ArrayBuffer.isView(current)) {
        const buffer = current.buffer;
        if (!seen.has(buffer)) {
          seen.add(buffer);
          if (!add(buffer.byteLength)) return Infinity;
        }
      } else if (current instanceof ArrayBuffer || (typeof SharedArrayBuffer !== "undefined" && current instanceof SharedArrayBuffer)) {
        if (!add(current.byteLength)) return Infinity;
      } else if (Array.isArray(current)) {
        if (!add(current.length * 8)) return Infinity;
        for (const entry of current) work.push(entry);
      } else if (current instanceof Map) {
        if (!add(current.size * 32)) return Infinity;
        for (const [key, entry] of current) work.push(key, entry);
      } else if (current instanceof Set) {
        if (!add(current.size * 24)) return Infinity;
        for (const entry of current) work.push(entry);
      } else {
        for (const key in current) {
          if (!Object.hasOwn(current, key)) continue;
          if (!add(24 + key.length * 2)) return Infinity;
          work.push((current as Record<string, unknown>)[key]);
        }
      }
    }
  }
  return bytes;
}

function replayDocumentByteLength(document: ReplayDocument, consoleBytes: number): number {
  return encodePacket({ ...document, runtime: new Uint8Array(), console: null }).byteLength +
    packetBinaryBytes(document.runtime.byteLength) - packetBinaryBytes(0) + consoleBytes - 1;
}

function replayAdmissionLimit(limits: ReplayDecodeLimits): number {
  let low = 0;
  let high = Math.min(limits.inflatedBytes, limits.compressedBytes);
  while (low < high) {
    const middle = low + Math.floor((high - low + 1) / 2);
    // Reserve deflateBound-style overhead and gzip framing for incompressible data.
    const bound = middle + Math.floor(middle / 4096) + Math.floor(middle / 16384) + Math.floor(middle / 33554432) + 31;
    if (bound <= limits.compressedBytes) low = middle;
    else high = middle - 1;
  }
  return low;
}

export async function encodeReplay(
  value: ReplayDocument,
  limits: ReplayDecodeLimits = DEFAULT_REPLAY_DECODE_LIMITS,
  signal?: AbortSignal,
  options?: { readonly snapshot?: boolean },
): Promise<Uint8Array> {
  signal?.throwIfAborted();
  assertReplayByteLimit(limits.compressedBytes);
  assertReplayByteLimit(limits.inflatedBytes);
  const chunks = encodePacketChunks(value, signal, options);
  let inflated = 0;
  const source = new ReadableStream<Uint8Array<ArrayBuffer>>({
    async pull(controller) {
      try {
        signal?.throwIfAborted();
        const next = await chunks.next();
        if (next.done) {
          controller.close();
          return;
        }
        inflated += next.value.byteLength;
        if (inflated > limits.inflatedBytes) {
          throw new ReplaySizeError(`Brera replay exceeds ${limits.inflatedBytes} inflated bytes`);
        }
        controller.enqueue(next.value.slice());
      } catch (error) {
        controller.error(error);
      }
    },
    async cancel() { await chunks.return(undefined); },
  });
  return readBounded(source.pipeThrough(new CompressionStream("gzip")), limits.compressedBytes, signal, "compressed");
}

export async function decodeReplayFile(
  file: Pick<File, "size" | "arrayBuffer">,
  signal?: AbortSignal,
): Promise<ReplayDocument> {
  signal?.throwIfAborted();
  if (file.size > DEFAULT_REPLAY_DECODE_LIMITS.compressedBytes) {
    throw new Error(`Brera replay exceeds ${DEFAULT_REPLAY_DECODE_LIMITS.compressedBytes} compressed bytes`);
  }
  const bytes = await abortableHostWait(file.arrayBuffer(), signal);
  signal?.throwIfAborted();
  return abortableHostWait(decodeReplay(new Uint8Array(bytes), DEFAULT_REPLAY_DECODE_LIMITS, signal), signal);
}

export async function decodeReplay(
  data: Uint8Array,
  limits: ReplayDecodeLimits = DEFAULT_REPLAY_DECODE_LIMITS,
  signal?: AbortSignal,
): Promise<ReplayDocument> {
  signal?.throwIfAborted();
  assertReplayByteLimit(limits.compressedBytes);
  assertReplayByteLimit(limits.inflatedBytes);
  if (data.byteLength > limits.compressedBytes) {
    throw new Error(`Brera replay exceeds ${limits.compressedBytes} compressed bytes`);
  }
  let value: Record<string, unknown>;
  try {
    const stream = new Blob([ownedBuffer(data)]).stream().pipeThrough(new DecompressionStream("gzip"));
    value = decodePacket<Record<string, unknown>>(
      await readBounded(stream, limits.inflatedBytes, signal),
    );
  } catch (error) {
    signal?.throwIfAborted();
    if (error instanceof ReplaySizeError) throw error;
    throw new Error("invalid Brera replay encoding", { cause: error });
  }
  signal?.throwIfAborted();
  if (
    value.kind !== "brera-replay" ||
    value.version !== REPLAY_VERSION ||
    typeof value.fingerprint !== "string" ||
    typeof value.startedAt !== "string" ||
    !(value.runtime instanceof Uint8Array) ||
    !isReplaySharedMemoryHandle(value.sharedMemoryNextHandle) ||
    (value.prompt !== undefined && (!isRecord(value.prompt) || typeof value.prompt.value !== "string" || !(value.prompt.position === null || Array.isArray(value.prompt.position) && value.prompt.position.length === 3 && value.prompt.position.every(Number.isSafeInteger)))) ||
    !value.console ||
    typeof value.console !== "object" ||
    !("version" in value.console) ||
    value.console.version !== 1 ||
    !Array.isArray(value.steps)
  ) {
    throw new Error("invalid or unsupported Brera replay");
  }
  try {
    new ConsoleModel().restore(value.console as ConsoleSnapshot);
  } catch (error) {
    throw new Error("invalid or unsupported Brera replay", { cause: error });
  }
  if (
    !Array.isArray(value.breakpoints) ||
    !value.breakpoints.every(isDebugBreakpoint) ||
    !value.steps.every(isReplayStep)
  ) {
    throw new Error("invalid or unsupported Brera replay");
  }
  if (!Number.isSafeInteger(value.protocolVersion) || (value.protocolVersion as number) < 1) {
    throw new Error("invalid replay protocol metadata");
  }
  const document = value as unknown as ReplayDocument;
  return document;
}

class ReplaySizeError extends Error {}

function assertReplayByteLimit(limit: number): void {
  if (!Number.isSafeInteger(limit) || limit < 1) {
    throw new Error("invalid replay byte limit");
  }
}

async function readBounded(
  stream: ReadableStream<Uint8Array>,
  limit: number,
  signal?: AbortSignal,
  kind = "inflated",
): Promise<Uint8Array> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let length = 0;
  const abort = () => { void reader.cancel(signal?.reason).catch(() => undefined); };
  signal?.addEventListener("abort", abort, { once: true });
  try {
    signal?.throwIfAborted();
    for (;;) {
      const { done, value } = await abortableHostWait(reader.read(), signal);
      signal?.throwIfAborted();
      if (done) break;
      length += value.byteLength;
      if (length > limit) {
        await reader.cancel();
        throw new ReplaySizeError(`Brera replay exceeds ${limit} ${kind} bytes`);
      }
      chunks.push(value);
    }
  } finally {
    signal?.removeEventListener("abort", abort);
    reader.releaseLock();
  }
  const result = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    result.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return result;
}

function isReplayStep(value: unknown): value is ReplayStep {
  if (!isRecord(value)) return false;
  const valid = (
    typeof value.generation === "string" &&
    typeof value.kind === "string" &&
    isReplayInput(value.input) &&
    typeof value.nextGeneration === "string" &&
    typeof value.nextKind === "string" &&
    isDigest(value.outputDigest) &&
    isDigest(value.consoleDigest) &&
    isDigest(value.runtimeDigest) &&
    isDigest(value.hostDigest) &&
    Array.isArray(value.hostResponses) &&
    value.hostResponses.every(isReplayHostResponse) &&
    (value.ruleLengths === undefined || (Array.isArray(value.ruleLengths) &&
      value.ruleLengths.every(length => Number.isSafeInteger(length) && length >= 0 && length <= MAX_CONSOLE_OPEN_TEXT))) &&
    (value.hostResponses.some(({ kind }: ReplayHostResponse) => kind === "asyncStart" || kind === "asyncRelease")
      ? isAsyncSnapshot(value.asyncState) : value.asyncState === null) &&
    (value.hostResponses.some(({ kind }: ReplayHostResponse) => kind === "sharedMemoryAllocate")
      ? isReplaySharedMemoryHandle(value.sharedMemoryNextHandle) : value.sharedMemoryNextHandle === null) &&
    isReplayOutcome(value.outcome)
  );
  if (
    !valid ||
    !isRecord(value.input) ||
    value.input.type !== "macroSkipClear" ||
    !isRecord(value.outcome)
  ) return valid;
  return value.generation === value.nextGeneration &&
    value.kind === value.nextKind &&
    value.outcome.type === "needInput" &&
    value.outcome.generation === value.generation &&
    value.outcome.kind === value.kind;
}

function isReplayInput(value: unknown): value is ReplayInput {
  if (!isRecord(value)) return false;
  if (value.countdown !== undefined &&
    (typeof value.countdown !== "string" || !/^Remaining \d{1,7}\.\d$/u.test(value.countdown))) return false;
  if (value.hostLine !== undefined &&
    (typeof value.hostLine !== "string" || value.hostLine.length > MAX_REPLAY_HOST_LINE_LENGTH)) return false;
  switch (value.type) {
    case "value":
      return (
        typeof value.value === "string" &&
        (value.echo === undefined || typeof value.echo === "boolean") &&
        (value.clearDraft === undefined || typeof value.clearDraft === "boolean") &&
        (value.messageSkip === undefined || typeof value.messageSkip === "boolean")
      );
    case "hotkey":
      return Number.isSafeInteger(value.value);
    case "mouse":
      return typeof value.value === "string" && isMouseInput(value.mouse);
    case "primitive":
      return isPrimitiveInput(value.value);
    case "timeout":
      return onlyReplayInputKeys(value, "hostLine");
    case "macroSkipClear":
      return onlyReplayInputKeys(value, "hostLine");
    default:
      return false;
  }
}

function onlyReplayInputKeys(value: Record<string, unknown>, ...optional: string[]): boolean {
  const allowed = new Set(["type", ...optional]);
  return Object.keys(value).every((key) => allowed.has(key));
}

function isMouseInput(value: unknown): boolean {
  return (
    isRecord(value) &&
    Number.isSafeInteger(value.button) &&
    typeof value.modifiers === "bigint" &&
    typeof value.mapColor === "bigint" &&
    (value.selectedText === null || typeof value.selectedText === "string")
  );
}

function isPrimitiveInput(value: unknown): boolean {
  return (
    isRecord(value) &&
    Number.isSafeInteger(value.eventType) &&
    Number.isSafeInteger(value.value) &&
    Number.isSafeInteger(value.x) &&
    Number.isSafeInteger(value.y) &&
    Number.isSafeInteger(value.mapColor) &&
    typeof value.buttonValue === "bigint" &&
    (value.buttonText === null || typeof value.buttonText === "string")
  );
}

function isReplayHostResponse(value: unknown): value is ReplayHostResponse {
  if (!isRecord(value) || typeof value.kind !== "string" || !isRecord(value.response)) {
    return false;
  }
  if (value.kind !== "textBox" && !isNondeterministicHost(value.kind as HostRequest["kind"])) return false;
  const response = value.response;
  if (response.type === "error") return typeof response.message === "string";
  switch (value.kind) {
    case "clock":
      return (
        response.type === "clock" &&
        isI64(response.packed) &&
        typeof response.text === "string" &&
        isI64(response.milliseconds)
      );
    case "lineString":
    case "textBox":
    case "hoveredButton":
    case "asyncError":
      return response.type === "text" && typeof response.value === "string";
    case "asyncWait":
      return isHostResponse(response) && response.type === "asyncTask" &&
        Number.isInteger(response.status) && response.status >= 0 && response.status <= 4;
    case "timer":
      return response.type === "unit";
    case "activeState":
    case "clientSize":
    case "keyState":
    case "mousePosition":
    case "memoryUsage":
    case "timePoint":
    case "updateCheck":
    case "asyncStart":
    case "asyncStatus":
    case "asyncCancel":
    case "asyncRelease":
    case "sharedMemoryAvailable":
    case "sharedMemoryAllocate":
    case "sharedMemorySize":
    case "sharedMemoryFree":
    case "sharedMemoryRead":
    case "sharedMemoryWrite":
    case "sharedMemoryAdd":
    case "sharedMemoryCompareExchange":
      return response.type === "integer" && isI64(response.value) &&
        (value.kind !== "memoryUsage" || BigInt(response.value) >= 0n);
    default:
      return false;
  }
}

function isReplayOutcome(value: unknown): value is ReplayOutcome {
  if (!isRecord(value)) return false;
  switch (value.type) {
    case "needInput":
      return typeof value.generation === "string" && typeof value.kind === "string";
    case "debugPause":
      return (
        typeof value.reason === "string" &&
        ["breakpoint", "conditionError", "pause", "step"].includes(value.reason) &&
        typeof value.function === "string" &&
        Number.isSafeInteger(value.source) &&
        Number.isSafeInteger(value.line)
      );
    case "halt":
      return typeof value.result === "string";
    case "fault":
      return typeof value.code === "string";
    default:
      return false;
  }
}

function isDebugBreakpoint(value: unknown): boolean {
  return (
    isRecord(value) &&
    Number.isSafeInteger(value.id) &&
    Number.isSafeInteger(value.source) &&
    Number.isSafeInteger(value.line) &&
    (value.condition === null || typeof value.condition === "string") &&
    typeof value.enabled === "boolean"
  );
}

function isDigest(value: unknown): boolean {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
}

function isI64(value: unknown): value is bigint | number {
  if (typeof value !== "bigint" && !Number.isSafeInteger(value)) return false;
  const integer = BigInt(value as bigint | number);
  return integer >= -(1n << 63n) && integer <= (1n << 63n) - 1n;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function replayOutcome(
  event: Extract<VmEvent, { type: "needInput" | "debugPause" | "halt" | "fault" }>,
): ReplayOutcome {
  switch (event.type) {
    case "needInput":
      return { type: "needInput", generation: String(event.generation), kind: event.kind };
    case "debugPause":
      return {
        type: "debugPause",
        reason: event.reason,
        function: event.function,
        source: event.span.source,
        line: event.span.line,
      };
    case "halt":
      return { type: "halt", result: String(event.result) };
    case "fault":
      return { type: "fault", code: event.fault.code };
  }
}

export function replayOutcomesEqual(actual: ReplayOutcome, expected: ReplayOutcome): boolean {
  switch (actual.type) {
    case "needInput":
      return expected.type === "needInput" && actual.generation === expected.generation && actual.kind === expected.kind;
    case "debugPause":
      return expected.type === "debugPause" && actual.reason === expected.reason &&
        actual.function === expected.function && actual.source === expected.source && actual.line === expected.line;
    case "halt":
      return expected.type === "halt" && actual.result === expected.result;
    case "fault":
      return expected.type === "fault" && actual.code === expected.code;
  }
}

export async function projectFingerprint(value: unknown, signal?: AbortSignal): Promise<string> {
  signal?.throwIfAborted();
  if (!largeFingerprint(value)) return digest(encodePacket(value));
  if (typeof Worker !== "undefined" && globalThis.__BRERA_WORKER_SOURCE__) {
    try {
      return await workerFingerprint(value, signal);
    } catch (error) {
      signal?.throwIfAborted();
      console.warn("Fingerprint worker unavailable", error);
    }
  }
  const hash = new Sha256();
  let pending = 0;
  for await (const chunk of encodePacketChunks(value, signal)) {
    hash.update(chunk);
    pending += chunk.byteLength;
    if (pending >= 4 * 1024 * 1024) {
      pending = 0;
      await schedulerYield();
    }
  }
  return digestHex(hash.digest());
}

async function workerFingerprint(value: unknown, signal?: AbortSignal): Promise<string> {
  const url = URL.createObjectURL(new Blob([globalThis.__BRERA_WORKER_SOURCE__!], { type: "text/javascript" }));
  let worker: Worker;
  try {
    worker = new Worker(url + "#fingerprint");
  } finally {
    URL.revokeObjectURL(url);
  }
  let failure: Error | undefined;
  let rejectPending: ((error: Error) => void) | undefined;
  worker.addEventListener("error", event => {
    failure = new Error(event.message || "Fingerprint worker failed");
    rejectPending?.(failure);
  });
  const exchange = async (message: "flush" | "digest"): Promise<unknown> => {
    if (failure) throw failure;
    return abortableHostWait(new Promise((resolve, reject) => {
      rejectPending = reject;
      worker.addEventListener("message", event => {
        rejectPending = undefined;
        resolve(event.data);
      }, { once: true });
      worker.postMessage(message);
    }), signal);
  };
  try {
    let pending = 0;
    for await (const chunk of encodePacketChunks(value, signal)) {
      if (failure) throw failure;
      // The packet encoder may reuse its backing buffer on the next yield.
      const owned = new Uint8Array(chunk);
      pending += owned.byteLength;
      worker.postMessage(owned, [owned.buffer]);
      if (pending >= 2 * 1024 * 1024) {
        await exchange("flush");
        pending = 0;
      }
    }
    const result = await exchange("digest");
    if (typeof result !== "string" || !/^[0-9a-f]{64}$/.test(result)) throw new Error("Invalid fingerprint worker response");
    return result;
  } finally {
    worker.terminate();
  }
}

function largeFingerprint(value: unknown): boolean {
  let remaining = 4 * 1024 * 1024;
  const visit = (entry: unknown, depth: number): boolean => {
    remaining -= 9;
    if (remaining <= 0 || depth > 100) return true;
    if (typeof entry === "string") remaining -= entry.length * 3;
    else if (entry instanceof Uint8Array) remaining -= entry.byteLength;
    else if (Array.isArray(entry)) {
      for (const child of entry) if (visit(child, depth + 1)) return true;
    } else if (entry && typeof entry === "object") {
      for (const [key, child] of Object.entries(entry)) {
        remaining -= key.length * 3 + 5;
        if (visit(child, depth + 1)) return true;
      }
    }
    return remaining <= 0;
  };
  return visit(value, 0);
}

export function replayConsoleDigest(value: ConsoleSnapshot): Promise<string> {
  return digest(encodePacket(canonicalConsole(value)));
}

export async function digest(data: Uint8Array): Promise<string> {
  const value = new Uint8Array(await crypto.subtle.digest("SHA-256", ownedBuffer(data)));
  return digestHex(value);
}

export function isNondeterministicHost(kind: HostRequest["kind"]): boolean {
  return isReplayVirtualHost(kind) || [
    "activeState",
    "clientSize",
    "clock",
    "hoveredButton",
    "keyState",
    "lineString",
    "mousePosition",
    "memoryUsage",
    "timePoint",
    "timer",
    "updateCheck",
  ].includes(kind);
}

function isReplayVirtualHost(kind: HostRequest["kind"]): boolean {
  return kind.startsWith("async") || kind.startsWith("sharedMemory");
}

function isReplaySharedMemoryHandle(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffff_ffff;
}

function requireReplaySharedMemoryHandle(value: unknown): number {
  if (!isReplaySharedMemoryHandle(value)) throw new Error("invalid replay shared memory state");
  return value;
}

function ownedBuffer(data: Uint8Array): ArrayBuffer {
  return data.buffer instanceof ArrayBuffer && data.byteOffset === 0 && data.byteLength === data.buffer.byteLength
    ? data.buffer
    : data.slice().buffer;
}

function canonicalConsole(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonicalConsole);
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value)
      .filter(([key]) => !["id", "nextId", "temporaryLineId"].includes(key))
      .map(([key, entry]) => [key, canonicalConsole(entry)]),
  );
}
