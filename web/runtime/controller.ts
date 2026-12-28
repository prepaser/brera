import type { LaunchTiming } from "./launch-timing.js";
import { isRuntimeConfigFile } from "./provider-project.js";
import type {
  ProgramBundle,
  ProgramSource,
  CompileDiagnostic,
  CompileStats,
  ConsoleDisplay,
  DebugBreakpoint,
  DebugBreakpointResolution,
  DebugCommand,
  GraphicsReadCache,
  RuntimeRequest,
  RuntimeResponse,
  SkippedFunctionDiagnostic,
  RuntimeValue,
  VmEvent,
} from "./protocol.js";
import { responseSourceOrder } from "./protocol.js";
import type { PrimitiveInput } from "./input-state.js";
import {
  WorkerTransport,
} from "./transport.js";
import { CompileArtifactCache, MAX_COMPILE_ARTIFACT_BYTES } from "./compile-cache.js";
import {
  AdaptiveTaskPool,
  cancelledAsyncTaskHandle,
  type AsyncTaskHandle,
} from "./async-pool.js";
import { SharedMemoryStore } from "./shared-memory.js";
import {
  decodeRuntimeSnapshot,
  type RuntimeSnapshotAsync,
} from "./runtime-snapshot.js";
import { RuntimeAsyncState } from "./runtime-async-state.js";
import {
  canSubmitMouseInput,
  inputEcho,
  inputValue,
} from "./runtime-input.js";
import {
  cloneDebugBreakpoints,
  debuggerCommandRequiresPause,
} from "./runtime-debugger.js";
import {
  abortableHostWait,
  schedulerYield,
} from "./runtime-helpers.js";
import {
  RuntimeHostBridge,
  type RuntimeHostHooks,
} from "./runtime-host-bridge.js";
import type {
  MouseInputSubmission,
  InputSubmissionOptions,
  RuntimeController,
  RuntimeInspection,
  VariablePage,
  RuntimeOptions,
  RuntimeState,
  SpecialCapability,
} from "./runtime-types.js";
import {
  cloneBundle,
} from "./editor-source-helpers.js";
import {
  mapCompileDiagnostics,
  mapSkippedFunctionDiagnostics,
  mapSourceIndex,
  RuntimeCompileError,
  RuntimeEvaluationError,
  RuntimeReloadError,
} from "./runtime-types.js";
export type {
  ApproximationEvent,
  HostCapabilities,
  InputSubmissionOptions,
  MouseInputSubmission,
  RuntimeController,
  RuntimeExecutionSummary,
  RuntimeFrame,
  RuntimeInspection,
  VariablePage,
  RuntimeOptions,
  RuntimeSpan,
  RuntimeState,
  SpecialCapability,
} from "./runtime-types.js";

export type RuntimeRestoreTransactionPhase = "prepared" | "committed" | "finalized" | "aborted";

export interface RuntimeRestoreTransaction {
  readonly runtime: RuntimeController;
  readonly snapshot: ReturnType<typeof decodeRuntimeSnapshot>;
  readonly lifecycleEpoch: number;
  readonly inputEpoch: number;
  readonly previousState: RuntimeState;
  readonly timeoutRemaining: number | null;
  readonly transactionId: bigint | number;
  phase: RuntimeRestoreTransactionPhase;
}

export interface RuntimeSelectionPause {
  readonly ready: Promise<void>;
  readonly readyOrHost: Promise<"ready" | "waitingHost">;
  readonly readyForReplacement: Promise<void>;
  replacementRevision(): number;
  canReplace(): boolean;
  advanceTimeout(): void;
  freezeTimeout(): void;
  resume(): Promise<void>;
}

interface RuntimeRestoreTransactionState {
  readonly snapshot: ReturnType<typeof decodeRuntimeSnapshot>;
  readonly lifecycleEpoch: number;
  readonly inputEpoch: number;
  readonly previousState: RuntimeState;
  readonly timeoutRemaining: number | null;
  transactionId: bigint | number;
  readonly previousAsync: ReturnType<RuntimeAsyncState["snapshotState"]>;
  readonly previousBreakpoints: readonly DebugBreakpoint[];
  readonly previousTimePoint: bigint;
  committed: boolean;
}

interface RuntimeRestorePublication {
  readonly event: VmEvent | null;
  readonly epoch: number;
  readonly inputTimeoutRemaining: number | null;
}

interface RuntimeSelectionPauseState {
  inputEpoch: number;
  inputGeneration: bigint | number | null;
  timeoutRemaining: number | null;
  inputCaptured: boolean;
  wasRunning: boolean;
  ready: Promise<void>;
  resolveReady: () => void;
  readyOrHost: Promise<"ready" | "waitingHost">;
  resolveReadyOrHost: (state: "ready" | "waitingHost") => void;
  readyForReplacement: Promise<void>;
  resolveReadyForReplacement: () => void;
  resetReadyForReplacement: () => void;
  leases: number;
  advancingLeases: number;
  advanceDeadline: number | null;
  resume: () => Promise<void>;
  readySettled: boolean;
  readyForReplacementSettled: boolean;
  resumePromise: Promise<void> | null;
  resumeGeneration: number;
  invalidated: boolean;
}
export {
  RuntimeCompileError,
  RuntimeEvaluationError,
  RuntimeReloadError,
  orderRuntimeSources,
} from "./runtime-types.js";

type RuntimeHooks = RuntimeHostHooks;

function isAbortError(error: unknown): boolean {
  return error instanceof DOMException
    ? error.name === "AbortError"
    : error instanceof Error && error.name === "AbortError";
}

interface DeferredArtifact {
  readonly parts: Blob[];
  readonly limit: number;
  bytes: number;
  longestRequestMs: number;
  readonly cacheKey: string;
  readonly signal: AbortSignal;
}

function deferredArtifact(cacheKey: string, signal: AbortSignal, stats: CompileStats, memory?: number): DeferredArtifact | null {
  const limit = compileArtifactLimit(stats, memory);
  if (!limit) return null;
  return { parts: [], bytes: 0, longestRequestMs: 0, cacheKey, signal, limit };
}

interface RuntimeOperation {
  readonly operation: number;
  readonly epoch: number;
  readonly cacheSignal: AbortSignal;
  readonly drained: Promise<void>;
}

type CompileStreamRequest = Extract<
  RuntimeRequest,
  { type: "loadStreamed" | "reloadStreamed" }
>;
type CompileArtifactResponse = Extract<
  RuntimeResponse,
  { type: "loaded" | "reloadPrepared" | "reloadRejected" }
>;

interface CompileCandidate {
  readonly sources: ProgramSource[];
  readonly hasHotkeySource: boolean;
  readonly sourceTexts: readonly string[];
  readonly streamedRequest: CompileStreamRequest;
  readonly cacheKey: string;
  readonly cachedProgram: Uint8Array | null;
}

export interface RuntimeReloadTransaction {
  readonly runtime: RuntimeController;
  readonly id: number;
}

interface RuntimeReloadState {
  id: number;
  previousState: "waitingInput" | "halted";
  pause: { resume(): void } | null;
  inputPause: RuntimeSelectionPause;
  workerId: bigint | number | null;
  pending: Promise<readonly CompileDiagnostic[]> | null;
  aborting: boolean;
  abortPromise: Promise<void> | null;
  candidate: CompileCandidate | null;
  response: Extract<RuntimeResponse, { type: "reloadPrepared" }> | null;
  timeoutRemaining: number | null;
  started: number;
  previousConsoleDisplay: ConsoleDisplay;
  previousHotkeyAvailable: boolean;
  previousCompileStats: CompileStats | null;
  previousSkippedFunctions: readonly SkippedFunctionDiagnostic[];
  previousArtifact: DeferredArtifact | null;
}

type BeforeInputSubmission = NonNullable<InputSubmissionOptions["beforeSubmit"]>;

const ESTIMATED_ARTIFACT_BYTES_PER_INSTRUCTION = 192;
const DEFAULT_STEP_BUDGET = 16_384;
const MIN_STEP_BUDGET = 16_384;
const MAX_STEP_BUDGET = 65_536;
const PRIMITIVE_INPUT_BUFFER_MS = 5_000;
const MAX_TIMER_DELAY_MS = 0x7fff_ffff;

export function compileArtifactLimit(
  stats: Pick<CompileStats, "sourceBytes" | "instructionCount">,
  memory?: number,
): number {
  const sourceBytes = Number(stats.sourceBytes);
  if (!Number.isSafeInteger(sourceBytes)) return 0;
  const estimate = sourceBytes + stats.instructionCount * ESTIMATED_ARTIFACT_BYTES_PER_INSTRUCTION;
  if (estimate <= MAX_COMPILE_ARTIFACT_BYTES) return MAX_COMPILE_ARTIFACT_BYTES;
  // Compact, instruction-heavy programs can fit. Charge the live VM against
  // the budget for these additional entries and enforce the limit as we write.
  if (!memory) return 0;
  const remaining = MAX_COMPILE_ARTIFACT_BYTES - memory;
  return remaining > sourceBytes ? remaining : 0;
}

export class RuntimeSession implements RuntimeController {
  readonly #transport: WorkerTransport;
  readonly #taskPool: AdaptiveTaskPool;
  readonly #sharedMemory = new SharedMemoryStore();
  #stepBudget: number;
  readonly #jitEnabled: RuntimeOptions["jitEnabled"];
  readonly #adaptiveStepBudget: boolean;
  readonly #onEvent: ((event: VmEvent) => void) | undefined;
  readonly #onDiagnostic: ((diagnostic: CompileDiagnostic) => void) | undefined;
  readonly #onLoadReport: RuntimeOptions["onLoadReport"];
  readonly #hostBridge: RuntimeHostBridge;
  readonly #hooks: RuntimeHooks;
  readonly #canCacheGraphics: () => boolean;
  readonly #compileCache = new CompileArtifactCache();
  #state: RuntimeState = "idle";
  #lifecycleEpoch = 0;
  #terminalDrain: Promise<void> = Promise.resolve();
  #faultEpoch: number | null = null;
  #transportFailure: Error | null = null;
  #operationEpoch = 0;
  #lifecycleOperationEpoch: number | null = null;
  readonly #asyncStarts = new Set<Promise<AsyncTaskHandle>>();
  #cacheAbortController = new AbortController();
  #operationTail: Promise<void> = Promise.resolve();
  #compileProgressOperation: number | null = null;
  #drive: { epoch: number; promise: Promise<void> } | null = null;
  #driveActive = false;
  #inputGeneration: bigint | number | null = null;
  #inputKind: Extract<VmEvent, { type: "needInput" }>["kind"] | null = null;
  #inputEvent: Extract<VmEvent, { type: "needInput" }> | null = null;
  #inputAccepted = false;
  #inputTimer: number | null = null;
  #inputDeadline: number | null = null;
  #inputEpoch = 0;
  #runtimeRevision = 0;
  #hotkeyAvailable = false;
  #hotkeyPending = false;
  #artifactContext: DeferredArtifact | null = null;
  #artifactTimer: number | null = null;
  #artifactPending = false;
  #compileStats: CompileStats | null = null;
  #skippedFunctions: readonly SkippedFunctionDiagnostic[] = [];
  #compileMetadataRevision = 0;
  #consoleDisplay: ConsoleDisplay = {
    windowX: 760,
    windowY: 480,
    fontSize: 18,
    lineHeight: 19,
    sizableWindow: true,
    buttonWrap: false,
    legacyLinefeed: false,
    maxLog: 5000,
    useMouse: true,
    useKeyMacro: true,
    fontName: "ＭＳ ゴシック",
    drawLineString: "-",
    foregroundColor: 0xc0c0c0,
    backgroundColor: 0,
  };
  #debugBreakpoints: readonly DebugBreakpoint[] = [];
  #debugPause: Extract<VmEvent, { type: "debugPause" }> | undefined;
  #drawLinePattern = "-";
  #hostVariablesDirty = false;
  #hostVariablesRevision = 0;
  #hostLineString: string | undefined;
  #hostLineOverride: string | null | undefined;
  #hostVariablesSync: { epoch: number; promise: Promise<void> } | null = null;
  #pendingPrimitiveInput: { input: PrimitiveInput; expiresAt: number; beforeSubmit?: BeforeInputSubmission } | null =
    null;
  #inputTimerHold: {
    event: Extract<VmEvent, { type: "needInput" }>;
    lifecycleEpoch: number;
    inputEpoch: number;
    count: number;
  } | null = null;
  #quickSnapshotTimeoutRemaining: number | null | undefined;
  #quickSnapshotInputEpoch: number | undefined;
  #quickSnapshotLifecycleEpoch: number | undefined;
  #pendingRestore: RuntimeRestoreTransactionState | null = null;
  #pendingReload: RuntimeReloadState | null = null;
  #nextReloadId = 1;
  #restoreSettled: Promise<void> = Promise.resolve();
  #resolveRestoreSettled: (() => void) | null = null;
  #selectionPause: RuntimeSelectionPauseState | null = null;
  #disposed = false;
  readonly #asyncState: RuntimeAsyncState;
  constructor(options: RuntimeOptions = {}, hooks: RuntimeHooks = {}) {
    this.#hooks = hooks;
    this.#canCacheGraphics = () => this.#stepBudget > 1 && Boolean(options.host?.graphicsReadPixels) &&
      (hooks.cacheGraphicsHost?.() ?? !(hooks.resolveHost || hooks.hostExchange || hooks.beforeExecution));
    this.#transport = new WorkerTransport({
      ...options,
      onFailure: (error) => {
        this.#transportFailure = error;
        this.failRuntime(error, this.#lifecycleEpoch);
      },
      onCompileProgress: (progress) => {
        const operation = this.#compileProgressOperation;
        if (operation !== null && this.ownsOperation(operation)) {
          options.onCompileProgress?.(progress);
        }
      },
    });
    this.#taskPool = new AdaptiveTaskPool(options, this.#sharedMemory);
    this.#stepBudget = options.stepBudget ?? DEFAULT_STEP_BUDGET;
    this.#jitEnabled = options.jitEnabled;
    this.#adaptiveStepBudget = options.stepBudget === undefined;
    this.#onEvent = options.onEvent;
    this.#onDiagnostic = options.onDiagnostic;
    this.#onLoadReport = options.onLoadReport;
    this.#asyncState = new RuntimeAsyncState({
      startTask: (functionName, arguments_, isCurrent) =>
        this.startAsyncTask(functionName, arguments_, isCurrent),
      isDisposed: () => this.#disposed,
      lifecycleEpoch: () => this.#lifecycleEpoch,
      onRevision: () => {
        this.#runtimeRevision += 1;
      },
    });
    this.#hostBridge = new RuntimeHostBridge({
      host: options.host ?? {},
      hooks,
      cacheGraphics: this.#canCacheGraphics,
      ...(options.hostMutationTimeoutMs === undefined
        ? {}
        : { hostMutationTimeoutMs: options.hostMutationTimeoutMs }),
      isDisposed: () => this.#disposed,
      lifecycleEpoch: () => this.#lifecycleEpoch,
      state: () => this.#state,
      setState: (state) => {
        this.#state = state;
      },
      request: (request, graphicsRead) => this.request(request, graphicsRead),
      sharedMemory: this.#sharedMemory,
      taskPool: this.#taskPool,
      asyncState: this.#asyncState,
      resumeFromResponse: (response) => this.resumeFromResponse(response),
      failRuntime: (error, epoch) => this.failRuntime(error, epoch),
    });
    runtimeInternals.set(this, {
      transport: this.#transport,
      request: (request) => this.request(request),
      restore: (data) => this.restore(data),
      restoreReplayAsync: (snapshot) => {
        this.assertSnapshotable();
        this.restoreAsyncTaskHistory(snapshot);
      },
      replaySharedMemoryNextHandle: () => this.#sharedMemory.nextHandle,
      restoreReplaySharedMemoryNextHandle: (handle) => this.#sharedMemory.restoreNextHandle(handle),
      prepareReplayRollback: (data, isCurrent) => this.prepareReplayRollback(data, isCurrent),
      prepareRestore: (data) => this.prepareRestore(data),
      commitRestore: (transactionId) => this.commitRestore(transactionId),
      finalizeRestore: (transactionId) => this.finalizeRestore(transactionId),
      isRestorePublicationCurrent: (publication) => this.isRestorePublicationCurrent(publication),
      publishRestore: (publication) => this.publishRestore(publication),
      failRestorePublication: (error, epoch) => this.failRuntime(error, epoch),
      abortRestore: (transactionId) => this.abortRestore(transactionId),
      state: () => this.#state,
      consoleDisplay: () => this.#consoleDisplay,
      inputCountdown: () => this.#state === "waitingInput" && this.#inputEvent?.displayTimeRemain
        ? this.inputTimeoutRemaining() : null,
      inputTimeoutRemaining: () => this.#state === "waitingInput"
        ? this.inputTimeoutRemaining() : null,
      inputTimerHeld: () => this.#inputTimerHold !== null ||
        (this.#selectionPause !== null && !this.#selectionPause.invalidated),
      failReloadRollback: (error) => {
        this.cancelAsyncTasks();
        this.failRuntime(
          new Error(`Hot reload rollback failed. Restart the runtime: ${error instanceof Error ? error.message : String(error)}`),
          this.#lifecycleEpoch,
          "E_HOT_RELOAD_ROLLBACK",
        );
      },
      syncHostVariables: () => this.initializeHostVariables(),
      invalidateHostVariables: () => this.invalidateHostVariables(),
      hostLineString: () => this.#hostLineString,
      overrideHostLine: (lineString) => {
        this.#hostLineOverride = lineString;
        this.invalidateHostVariables();
      },
      submitMouseInput: (value, mouse, beforeSubmit) => this.submitMouseInput(value, mouse, beforeSubmit),
      submitPrimitiveInput: (input, beforeSubmit) => this.submitPrimitiveInput(input, beforeSubmit),
      submitHotkeyInput: (keyData, beforeSubmit) =>
        this.submitHotkeyInput(keyData, beforeSubmit),
      clearMacroMessageSkip: () => this.clearMacroMessageSkip(),
      hotkeyAvailable: () => this.#hotkeyAvailable,
      reload: (bundle, onCommitted) => this.reload(bundle, onCommitted),
      beginReload: () => this.beginReload(),
      finalizeReload: (id) => this.finalizeReload(id),
      abortReload: (id) => this.abortReload(id),
      evaluate: (expression) => this.evaluate(expression),
      mutateVariables: (changes) => this.mutateVariables(changes),
      configureDebugger: (breakpoints) => this.configureDebugger(breakpoints),
      debugBreakpoints: () => this.#debugBreakpoints,
      debugCommand: (command) => this.debugCommand(command),
      startAsyncTask: (functionName, arguments_) =>
        this.startTrackedAsyncTask(functionName, arguments_),
      assertSnapshotable: () => this.assertSnapshotable(),
      snapshotToken: () => this.snapshotToken(),
      assertSnapshotCurrent: (token) => this.assertSnapshotCurrent(token),
      cancelAsyncTasks: () => this.cancelAsyncTasks(),
      cancelHostMutations: () => this.invalidateHostMutations(),
      drainHostMutations: () => this.#hostBridge.drainMutations(),
      clearSharedMemory: () => this.clearSharedMemory(),
      prepareQuickSnapshot: () => this.prepareQuickSnapshot(),
      holdInputTimer: () => this.holdInputTimer(),
      encodeSnapshot: (runtime) => this.encodeSnapshot(runtime),
      pauseForSelection: () => this.pauseForSelection(),
    });
  }

  async prepareProject(bundle: ProgramBundle): Promise<Extract<RuntimeResponse, { type: "projectPrepared" }>> {
    this.ensureActive();
    const response = await this.#transport.request({
      type: "prepareProject",
      bundle: {
        profile: bundle.profile,
        sources: [],
        ...(bundle.gamebaseVersionDefined === undefined
          ? {}
          : { gamebaseVersionDefined: bundle.gamebaseVersionDefined }),
        ...(bundle.projectConfig ? { projectConfig: bundle.projectConfig } : {}),
      },
      dataFiles: bundle.dataFiles?.filter(({ path }) => isRuntimeConfigFile(path) || /(?:^|[\\/])_replace\.csv$/i.test(path)) ?? [],
    });
    this.expect(response, "projectPrepared");
    return response;
  }

  async load(bundle: ProgramBundle, timing?: LaunchTiming): Promise<void> {
    this.ensureActive();
    const lifecycle = this.beginRuntimeOperation("reset");
    return this.finishLifecycleOperation(
      lifecycle,
      this.enqueueOperation(
        lifecycle.operation,
        async () => {
          await lifecycle.drained;
          await this.loadCandidate(bundle, lifecycle.operation, lifecycle.cacheSignal, timing);
        },
        undefined,
      ),
    );
  }

  private async prepareCompileCandidate(
    bundle: ProgramBundle,
    mode: "load" | "reload",
    operation: number,
    cacheSignal: AbortSignal,
    timing?: LaunchTiming,
  ): Promise<CompileCandidate | null> {
    const prepared = timing?.start("Compile key");
    const { dataFiles = [], hotkeySource, ...program } = cloneBundle(bundle);
    const sources = program.sources;
    if (hotkeySource) sources.push(hotkeySource);
    const settings = structuredClone({ ...program, sources: [] });
    const { descriptors, digests } = await this.#compileCache.hashSources(sources, cacheSignal);
    const streamedRequest = {
      type: mode === "load" ? "loadStreamed" : "reloadStreamed",
      bundle: settings,
      sources: descriptors,
      dataFiles,
    } satisfies CompileStreamRequest;
    const keyRequest = mode === "reload"
      ? { ...streamedRequest, type: "loadStreamed" as const }
      : streamedRequest;
    const cacheKey = await this.#compileCache.streamedKey(
      this.#transport.prepare(keyRequest).packet,
      digests,
      cacheSignal,
    );
    if (!this.ownsOperation(operation)) return null;
    prepared?.();
    const lookup = timing?.start("Cache lookup");
    const cachedProgram = await this.#compileCache.get(cacheKey, cacheSignal);
    lookup?.(cachedProgram ? `${cachedProgram.byteLength} B` : "miss");
    if (!this.ownsOperation(operation)) return null;
    return {
      sources,
      hasHotkeySource: hotkeySource !== undefined,
      sourceTexts: sources.map(({ text }) => text),
      streamedRequest,
      cacheKey,
      cachedProgram: cachedProgram ?? null,
    };
  }

  private async requestCompileCandidate(
    candidate: CompileCandidate,
    mode: "load" | "reload",
    operation: number,
    cacheSignal: AbortSignal,
    timing?: LaunchTiming,
  ): Promise<RuntimeResponse | null> {
    const { cachedProgram, cacheKey, streamedRequest, sourceTexts } = candidate;
    let response = cachedProgram
      ? await this.#transport.request({
          type: mode === "load" ? "loadArtifact" : "reloadArtifact",
          cacheIdentity: cacheKey,
          artifact: cachedProgram,
        }, undefined, timing)
      : await this.requestStreamed(
          operation,
          { ...streamedRequest, cacheIdentity: cacheKey },
          sourceTexts,
          timing,
        );
    if (!this.ownsOperation(operation)) return mode === "reload" ? response : null;
    if (cachedProgram && response.type === "error") {
      await this.#compileCache.delete(cacheKey, cacheSignal);
      if (!this.ownsOperation(operation)) return null;
      response = await this.requestStreamed(
        operation,
        { ...streamedRequest, cacheIdentity: cacheKey },
        sourceTexts,
        timing,
      );
      if (!this.ownsOperation(operation)) return mode === "reload" ? response : null;
    }
    return response;
  }

  private async persistCompileArtifact(
    candidate: CompileCandidate,
    response: CompileArtifactResponse,
    operation: number,
    cacheSignal: AbortSignal,
  ): Promise<boolean> {
    if (!response.artifact) return true;
    await this.#compileCache.put(candidate.cacheKey, response.artifact, cacheSignal);
    return this.ownsOperation(operation);
  }

  private async loadCandidate(
    bundle: ProgramBundle,
    operation: number,
    cacheSignal: AbortSignal,
    timing?: LaunchTiming,
  ): Promise<void> {
    const started = performance.now();
    const candidate = await this.prepareCompileCandidate(bundle, "load", operation, cacheSignal, timing);
    if (!candidate || !this.ownsOperation(operation)) return;
    const response = await this.requestCompileCandidate(candidate, "load", operation, cacheSignal, timing);
    if (!response || !this.ownsOperation(operation)) return;
    const sourceOrder = responseSourceOrder(response, candidate.sources.length);
    if (response.type === "compileFailed") {
      const diagnostics = mapCompileDiagnostics(response.diagnostics, sourceOrder);
      for (const diagnostic of diagnostics)
        this.reportDiagnostic(diagnostic);
      throw new RuntimeCompileError(
        response.diagnostics,
        candidate.sources,
        sourceOrder,
      );
    }
    this.expect(response, "loaded");
    this.clearAsyncTaskHistory();
    if (response.artifact) {
      if (!await this.persistCompileArtifact(candidate, response, operation, cacheSignal) ||
        !this.ownsOperation(operation)) return;
    }
    this.#consoleDisplay = response.consoleDisplay;
    this.#drawLinePattern = response.consoleDisplay.drawLineString;
    this.invalidateHostVariables(true);
    this.#hotkeyAvailable = candidate.hasHotkeySource;
    const diagnostics = mapCompileDiagnostics(response.diagnostics, sourceOrder);
    for (const diagnostic of diagnostics)
      this.reportDiagnostic(diagnostic);
    this.#recordCompileMetadata(
      response.stats,
      mapSkippedFunctionDiagnostics(response.skippedFunctions, sourceOrder),
    );
    const artifact = response.artifact ?? (response.cacheHit ? candidate.cachedProgram : null);
    if (artifact) {
      this.#taskPool.configure({ type: "loadArtifact", cacheIdentity: candidate.cacheKey, artifact });
    } else {
      const taskRequest = candidate.streamedRequest.type === "reloadStreamed"
        ? { ...candidate.streamedRequest, type: "loadStreamed" as const }
        : candidate.streamedRequest;
      this.#taskPool.configure(
        { ...taskRequest, cacheIdentity: candidate.cacheKey },
        candidate.sourceTexts,
      );
    }
    if (!response.cacheHit && !response.artifact) {
      this.#artifactContext = deferredArtifact(candidate.cacheKey, cacheSignal, response.stats, this.#transport.compileMemory);
    }
    this.#state = "ready";
    this.clearInputWait();
    this.#debugBreakpoints = [];
    this.reportLoad(response.stats, response.cacheHit, performance.now() - started);
  }

  private async beginReload(): Promise<number> {
    this.ensureActive();
    this.ensureNotExiting("hot reload");
    if (this.#pendingRestore || this.#pendingReload) throw new Error("runtime transition is already pending");
    if (this.#state !== "waitingInput" && this.#state !== "halted") throw new Error(`hot reload requires a stable runtime, got ${this.#state}`);
    const inputPause = this.pauseForSelection();
    inputPause.advanceTimeout();
    const state: RuntimeReloadState = {
      inputPause,
      id: this.#nextReloadId++, previousState: this.#state, pause: null, workerId: null,
      pending: null, aborting: false, abortPromise: null, candidate: null, response: null, timeoutRemaining: this.inputTimeoutRemaining(), started: performance.now(),
      previousConsoleDisplay: this.#consoleDisplay, previousHotkeyAvailable: this.#hotkeyAvailable,
      previousCompileStats: this.#compileStats, previousSkippedFunctions: this.#skippedFunctions,
      previousArtifact: this.#artifactContext,
    };
    this.#pendingReload = state;
    this.beginRestoreWait();
    try {
      await inputPause.ready;
      const starts = await Promise.allSettled([...this.#asyncStarts]);
      const failedStart = starts.find((result) => result.status === "rejected");
      if (failedStart?.status === "rejected") throw failedStart.reason;
      if (this.#pendingReload !== state || this.#disposed) throw new Error("runtime changed while reload was pending");
      const pause = await this.#taskPool.pause();
      if (this.#pendingReload !== state || this.#disposed) {
        pause.resume();
        throw new Error("runtime changed while reload was pending");
      }
      state.pause = pause;
      state.timeoutRemaining = this.inputTimeoutRemaining();
      return state.id;
    } catch (error) {
      if (this.#pendingReload === state) {
        this.#pendingReload = null;
        this.finishRestoreWait();
      }
      await inputPause.resume();
      throw error;
    }
  }

  private async finalizeReload(id: number): Promise<void> {
    const state = this.#pendingReload;
    if (!state || state.id !== id || state.workerId === null || !state.candidate || !state.response) throw new Error("reload transaction is not committed");
    try {
      this.cancelAsyncTasks();
      await this.#taskPool.cancelAllAndWait();
      const response = await this.request({ type: "reloadFinalize", transactionId: state.workerId });
      this.expect(response, "reloadFinalized");
      if (this.#pendingReload !== state || this.#disposed) return;
      const candidate = state.candidate;
      const loaded = state.response;
      const artifact = loaded.cacheHit ? candidate.cachedProgram : null;
      if (artifact) {
        this.#taskPool.configure({ type: "loadArtifact", cacheIdentity: candidate.cacheKey, artifact });
      } else {
        this.#taskPool.configure({ ...candidate.streamedRequest, type: "loadStreamed", cacheIdentity: candidate.cacheKey }, candidate.sourceTexts);
      }
      this.#state = state.previousState;
      this.resumeInputTimer(state.timeoutRemaining);
      this.reportLoad(loaded.stats, loaded.cacheHit, performance.now() - state.started);
      this.#pendingReload = null;
      this.finishRestoreWait();
      this.scheduleDeferredArtifact();
      state.pause?.resume();
      await state.inputPause.resume();
    } catch (error) {
      if (this.#pendingReload === state) {
        this.#pendingReload = null;
        this.finishRestoreWait();
        this.#taskPool.dispose();
        state.pause?.resume();
        this.failRuntime(error, this.#lifecycleEpoch, "E_HOT_RELOAD_FINALIZE");
      }
      await state.inputPause.resume();
      throw error;
    }
  }

  private async abortReload(id: number): Promise<void> {
    const state = this.#pendingReload;
    if (!state || state.id !== id) return;
    if (state.abortPromise) return state.abortPromise;
    state.aborting = true;
    state.abortPromise = this.abortReloadState(state);
    return state.abortPromise;
  }

  private async abortReloadState(state: RuntimeReloadState): Promise<void> {
    try {
      await state.pending?.catch(() => undefined);
      if (this.#pendingReload !== state || this.#disposed) return;
      if (state.workerId !== null) {
        const response = await this.request({ type: "reloadAbort", transactionId: state.workerId });
        this.expect(response, "reloadAborted");
      }
      if (this.#pendingReload !== state || this.#disposed) return;
      this.clearDeferredArtifact();
      this.#consoleDisplay = state.previousConsoleDisplay;
      this.#drawLinePattern = state.previousConsoleDisplay.drawLineString;
      this.#hotkeyAvailable = state.previousHotkeyAvailable;
      this.#compileStats = state.previousCompileStats;
      this.#skippedFunctions = state.previousSkippedFunctions;
      this.#compileMetadataRevision += 1;
      if (state.previousArtifact) this.#artifactContext = { ...state.previousArtifact, signal: this.#cacheAbortController.signal };
      this.#state = state.previousState;
      this.invalidateHostVariables(true);
      await this.initializeHostVariables();
      this.resumeInputTimer(state.timeoutRemaining);
      this.scheduleDeferredArtifact();
    } catch (error) {
      this.failRuntime(error, this.#lifecycleEpoch, "E_HOT_RELOAD_ROLLBACK");
      throw error;
    } finally {
      if (this.#pendingReload === state) {
        this.#pendingReload = null;
        this.finishRestoreWait();
      }
      state.pause?.resume();
      await state.inputPause.resume();
    }
  }

  private async reload(
    bundle: ProgramBundle,
    onCommitted?: () => void,
  ): Promise<readonly CompileDiagnostic[]> {
    this.ensureActive();
    this.ensureNotExiting("hot reload");
    if (this.#state !== "waitingInput" && this.#state !== "halted") {
      throw new Error(`hot reload requires a stable input wait or halted runtime, got ${this.#state}`);
    }
    const ownTransaction = this.#pendingReload === null;
    const transactionId = ownTransaction ? await this.beginReload() : this.#pendingReload!.id;
    const checkpoint = this.#pendingReload;
    if (!checkpoint || checkpoint.id !== transactionId) return [];
    if (!checkpoint.pause) throw new Error("reload preparation is still pending");
    if (checkpoint.workerId !== null) throw new Error("reload transaction is already committed");
    const previousState = this.#state;
    const operation = this.beginOperation();
    const cacheSignal = this.#cacheAbortController.signal;
    this.clearDeferredArtifact();
    const timeoutRemaining = this.suspendInputTimer();
    checkpoint.inputPause.freezeTimeout();
    checkpoint.timeoutRemaining = timeoutRemaining;
    this.invalidateLifecycle();
    this.invalidateHostMutations();
    const drainedHostMutations = this.#hostBridge.drainMutations();
    this.#state = "reloading";
    const pending = this.enqueueOperation(
      operation,
      async () => {
        try {
          await drainedHostMutations;
          return await this.reloadCandidate(
            bundle,
            timeoutRemaining,
            operation,
            cacheSignal,
            onCommitted,
            checkpoint,
          );
        } catch (error) {
          if (!this.ownsOperation(operation)) return [];
          if (this.#faultEpoch === this.#lifecycleEpoch) throw error;
          this.#state = previousState;
          this.resumeInputTimer(timeoutRemaining);
          if (previousState === "waitingInput" && this.#inputGeneration !== null) {
            const generation = this.#inputGeneration;
            queueMicrotask(() => this.flushPendingPrimitiveInput(generation));
          }
          throw error;
        }
      },
      [],
    );
    checkpoint.pending = pending;
    try {
      const diagnostics = await pending;
      if (checkpoint.aborting) throw new DOMException("reload was aborted", "AbortError");
      if (ownTransaction && this.#pendingReload === checkpoint) await this.finalizeReload(transactionId);
      return diagnostics;
    } catch (error) {
      if (ownTransaction) await this.abortReload(transactionId);
      throw error;
    }
  }

  private async reloadCandidate(
    bundle: ProgramBundle,
    timeoutRemaining: number | null,
    operation: number,
    cacheSignal: AbortSignal,
    onCommitted: (() => void) | undefined,
    checkpoint: RuntimeReloadState,
  ): Promise<readonly CompileDiagnostic[]> {
    const candidate = await this.prepareCompileCandidate(bundle, "reload", operation, cacheSignal);
    if (!candidate || !this.ownsOperation(operation)) return [];
    const response = await this.requestCompileCandidate(candidate, "reload", operation, cacheSignal);
    if (!response) return [];
    if (!this.ownsOperation(operation) || this.#pendingReload !== checkpoint || checkpoint.aborting) {
      if (response.type === "reloadPrepared" && !this.#disposed) {
        const aborted = await this.request({ type: "reloadAbort", transactionId: response.transactionId });
        this.expect(aborted, "reloadAborted");
      }
      return [];
    }
    const sourceOrder = responseSourceOrder(response, candidate.sources.length);
    if (response.type === "compileFailed") {
      const diagnostics = mapCompileDiagnostics(response.diagnostics, sourceOrder);
      for (const diagnostic of diagnostics)
        this.reportDiagnostic(diagnostic);
      throw new RuntimeCompileError(
        response.diagnostics,
        candidate.sources,
        sourceOrder,
      );
    }
    if (response.type === "reloadRejected") {
      const diagnostics = mapCompileDiagnostics(response.diagnostics, sourceOrder);
      for (const diagnostic of diagnostics)
        this.reportDiagnostic(diagnostic);
      throw new RuntimeReloadError(
        response.reason,
        response.issues.map((issue) => ({
          ...issue,
          index: issue.kind === "source" && issue.index !== null
            ? mapSourceIndex(sourceOrder, issue.index)
            : issue.index,
        })),
      );
    }
    this.expect(response, "reloadPrepared");
    checkpoint.workerId = response.transactionId;
    checkpoint.candidate = candidate;
    checkpoint.response = response;
    checkpoint.timeoutRemaining = timeoutRemaining;
    const committed = await this.request({ type: "reloadCommit", transactionId: response.transactionId });
    this.expect(committed, "reloadCommitted");
    if (!this.ownsOperation(operation) || this.#pendingReload !== checkpoint || checkpoint.aborting) return [];
    checkpoint.inputPause.advanceTimeout();
    onCommitted?.();
    this.clearDeferredArtifact();
    this.#pendingPrimitiveInput = null;
    this.#consoleDisplay = response.consoleDisplay;
    this.#drawLinePattern = response.consoleDisplay.drawLineString;
    this.invalidateHostVariables(true);
    this.#hotkeyAvailable = candidate.hasHotkeySource;
    const diagnostics = mapCompileDiagnostics(response.diagnostics, sourceOrder);
    for (const diagnostic of diagnostics)
      this.reportDiagnostic(diagnostic);
    this.#recordCompileMetadata(
      response.stats,
      mapSkippedFunctionDiagnostics(response.skippedFunctions, sourceOrder),
    );
    if (!response.cacheHit) {
      this.#artifactContext = deferredArtifact(candidate.cacheKey, cacheSignal, response.stats, this.#transport.compileMemory);
    }
    return diagnostics.concat(this.#skippedFunctions.flatMap(skipped => skipped.diagnostics));
  }

  async start(): Promise<void> {
    this.ensureActive();
    if (this.#selectionPause) {
      if (this.#state === "ready") this.#selectionPause.wasRunning = true;
      return this.#selectionPause.ready;
    }
    const epoch = this.#lifecycleEpoch;
    if (this.#drive?.epoch === epoch) return this.#drive.promise;
    if (this.#state !== "ready" && this.#state !== "running") {
      throw new Error(`cannot start runtime from ${this.#state}`);
    }
    this.#driveActive = true;
    const drive = this.drive().finally(() => {
      this.#driveActive = false;
      if (this.#drive?.promise === drive) this.#drive = null;
    });
    this.#drive = { epoch, promise: drive };
    return drive;
  }

  private async drive(): Promise<void> {
    const epoch = this.#lifecycleEpoch;
    try {
      await this.initializeHostVariables();
    } catch (error) {
      if (epoch !== this.#lifecycleEpoch) return;
      this.failRuntime(error, epoch);
      throw error;
    }
    if (epoch !== this.#lifecycleEpoch) return;
    this.#state = "running";
    if (this.#selectionPause) {
      this.markSelectionPauseReady();
      return;
    }
    let yieldedAt = performance.now();
    while (this.#state === "running") {
      const started = performance.now();
      let response: RuntimeResponse;
      try {
        response = await this.request({
          type: "run",
          budget: this.#stepBudget,
          ...(this.#jitEnabled?.() ? { jitEnabled: true } : {}),
        });
      } catch (error) {
        if (epoch !== this.#lifecycleEpoch) return;
        this.failRuntime(error, epoch);
        throw error;
      }
      if (epoch !== this.#lifecycleEpoch) return;
      if (response.type === "error") {
        const error = new Error(response.message);
        this.failRuntime(error, epoch);
        throw error;
      }
      if (response.type !== "event") {
        const error = new Error(`unexpected response ${response.type}`);
        this.failRuntime(error, epoch);
        throw error;
      }
      if (
        this.#adaptiveStepBudget &&
        (response.event.type === "yield" || response.event.type === "outputBatch")
      ) {
        this.tuneStepBudget(performance.now() - started);
      }
      this.handleEvent(response.event);
      if (this.#selectionPause) {
        this.markSelectionPauseReady();
        return;
      }
      if (
        response.event.type !== "yield" &&
        response.event.type !== "outputBatch"
      ) {
        return;
      }
      if (
        response.event.type === "outputBatch" &&
        performance.now() - yieldedAt >= 8
      ) {
        await schedulerYield();
        yieldedAt = performance.now();
      }
    }
  }

  private tuneStepBudget(elapsedMs: number): void {
    if (elapsedMs < 2 && this.#stepBudget < MAX_STEP_BUDGET) {
      this.#stepBudget = Math.min(MAX_STEP_BUDGET, this.#stepBudget * 2);
    } else if (elapsedMs > 12 && this.#stepBudget > MIN_STEP_BUDGET) {
      this.#stepBudget = Math.max(MIN_STEP_BUDGET, Math.ceil(this.#stepBudget / 2));
    }
  }

  async submitInput(
    value: string,
    echo = false,
    options: InputSubmissionOptions = {},
  ): Promise<void> {
    await this.submitValue(value, undefined, echo, options.messageSkip ?? false, options.beforeSubmit);
  }

  private async clearMacroMessageSkip(): Promise<void> {
    this.ensureActive();
    this.ensureNotExiting("macro skip cancellation");
    if (this.#pendingRestore || this.#state === "reloading") {
      throw new Error("macro skip cancellation is unavailable during restore or reload");
    }
    const lifecycleEpoch = this.#lifecycleEpoch;
    const response = await this.request({ type: "clearMacroMessageSkip" });
    if (lifecycleEpoch !== this.#lifecycleEpoch || this.#disposed) return;
    this.expect(response, "empty");
  }

  async submitMouseInput(
    value: string,
    mouse: MouseInputSubmission,
    beforeSubmit?: BeforeInputSubmission,
  ): Promise<boolean> {
    if (!canSubmitMouseInput(this.#state, this.#inputEvent, mouse)) return false;
    return this.submitValue(value, mouse, inputEcho(mouse), false, beforeSubmit);
  }

  private async submitValue(
    value: string,
    mouse?: MouseInputSubmission,
    echo = inputEcho(mouse),
    messageSkip = false,
    beforeSubmit?: BeforeInputSubmission,
  ): Promise<boolean> {
    this.ensureActive();
    if (this.#state !== "waitingInput" || this.#inputGeneration === null) {
      throw new Error("runtime is not waiting for input");
    }
    if (!this.#inputAccepted)
      throw new Error("this timed wait does not accept input");
    if (beforeSubmit && !await this.prepareInputSubmission(beforeSubmit)) return false;
    this.#pendingPrimitiveInput = null;
    this.cancelArtifactTimer();
    const generation = this.#inputGeneration;
    const event = this.#inputEvent;
    const deadline = this.#inputDeadline;
    const kind = this.#inputKind;
    this.clearInputWait();
    const lifecycleEpoch = this.#lifecycleEpoch;
    const inputEpoch = this.#inputEpoch;
    this.#state = "running";
    let response: RuntimeResponse;
    try {
      response = await this.request({
        type: "input",
        generation,
        ...(messageSkip ? { messageSkip: true } : {}),
        echo,
        value: echo ? { type: "string", value } : inputValue(kind, value),
        ...(mouse
          ? {
              mouseButton: mouse.button,
              modifiers: mouse.modifiers,
              mapColor: mouse.mapColor,
              ...(mouse.selectedText === null
                ? {}
                : { selectedText: mouse.selectedText }),
            }
          : {}),
      });
    } catch (error) {
      if (!this.ownsInputSubmission(lifecycleEpoch, inputEpoch)) return false;
      this.#state = "waitingInput";
      if (event) this.restoreRejectedInput(event, deadline);
      throw error;
    }
    if (!this.ownsInputSubmission(lifecycleEpoch, inputEpoch)) return false;
    if (response.type === "error") {
      this.#state = "waitingInput";
      if (event) this.restoreRejectedInput(event, deadline);
      throw new Error(response.message);
    }
    this.resumeFromResponse(response);
    return true;
  }

  private async prepareInputSubmission(beforeSubmit: BeforeInputSubmission): Promise<boolean> {
    const event = this.#inputEvent;
    const generation = this.#inputGeneration;
    const epoch = this.#lifecycleEpoch;
    const current = () => !this.#disposed && this.#lifecycleEpoch === epoch &&
      this.#state === "waitingInput" && this.#inputEvent === event &&
      this.#inputGeneration === generation;
    const release = this.holdInputTimer();
    try {
      return await beforeSubmit() !== false && current();
    } finally {
      release();
    }
  }

  private restoreRejectedInput(event: Extract<VmEvent, { type: "needInput" }>, deadline: number | null): void {
    this.handleEvent(deadline === null ? event : {
      ...event, timeoutMs: Math.max(0, Math.ceil(deadline - performance.now())),
    });
  }

  async submitPrimitiveInput(input: PrimitiveInput, beforeSubmit?: BeforeInputSubmission): Promise<boolean> {
    this.ensureActive();
    if (
      this.#state !== "waitingInput" ||
      this.#inputGeneration === null ||
      this.#inputKind !== "primitiveMouseKey"
    ) {
      if (
        this.#state === "running" ||
        (this.#state === "waitingInput" && this.#inputKind === "enterKey")
      ) {
        this.#pendingPrimitiveInput = {
          input,
          expiresAt: performance.now() + PRIMITIVE_INPUT_BUFFER_MS,
          ...(beforeSubmit ? { beforeSubmit } : {}),
        };
      } else {
        this.#pendingPrimitiveInput = null;
      }
      return false;
    }
    this.#pendingPrimitiveInput = null;
    if (beforeSubmit && !await this.prepareInputSubmission(beforeSubmit)) return false;
    const generation = this.#inputGeneration;
    const event = this.#inputEvent;
    const lifecycleEpoch = this.#lifecycleEpoch;
    this.cancelArtifactTimer();
    this.clearInputWait();
    const inputEpoch = this.#inputEpoch;
    this.#state = "running";
    let response: RuntimeResponse;
    try {
      response = await this.request({
        type: "primitiveInput",
        generation,
        ...input,
      });
    } catch (error) {
      if (!this.ownsInputSubmission(lifecycleEpoch, inputEpoch)) return false;
      this.#state = "waitingInput";
      if (event) this.handleEvent(event);
      throw error;
    }
    if (!this.ownsInputSubmission(lifecycleEpoch, inputEpoch)) return false;
    if (response.type === "error") {
      this.#state = "waitingInput";
      if (event) this.handleEvent(event);
      throw new Error(response.message);
    }
    this.resumeFromResponse(response);
    return true;
  }

  private flushPendingPrimitiveInput(generation: bigint | number): void {
    const pending = this.#pendingPrimitiveInput;
    if (!pending) return;
    if (pending.expiresAt < performance.now()) {
      this.#pendingPrimitiveInput = null;
      return;
    }
    if (
      this.#state !== "waitingInput" ||
      this.#inputGeneration !== generation ||
      this.#inputKind !== "primitiveMouseKey"
    )
      return;
    this.#pendingPrimitiveInput = null;
    void this.submitPrimitiveInput(pending.input, pending.beforeSubmit).catch(() => undefined);
  }

  async submitHotkeyInput(
    keyData: number,
    beforeSubmit?: BeforeInputSubmission,
  ): Promise<boolean> {
    this.ensureActive();
    if (
      !this.#hotkeyAvailable ||
      this.#hotkeyPending ||
      this.#state !== "waitingInput" ||
      !this.#inputAccepted
    ) {
      return false;
    }
    const lifecycleEpoch = this.#lifecycleEpoch;
    const inputEpoch = this.#inputEpoch;
    const event = this.#inputEvent;
    this.#hotkeyPending = true;
    try {
      const response = await this.request({ type: "hotkey", keyData });
      if (
        this.#lifecycleEpoch !== lifecycleEpoch ||
        this.#inputEpoch !== inputEpoch ||
        this.#state !== "waitingInput" ||
        this.#inputEvent !== event
      ) {
        return false;
      }
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "hotkey")
        throw new Error(`unexpected response ${response.type}`);
      if (response.value === null || BigInt(response.value) === -1n)
        return false;
      return await this.submitValue(String(response.value), undefined, false, false, beforeSubmit);
    } finally {
      this.#hotkeyPending = false;
    }
  }

  async inspect(targets?: readonly string[], page?: VariablePage): Promise<RuntimeInspection> {
    this.ensureActive();
    if (this.#pendingRestore || this.#state === "reloading") {
      throw new Error("runtime inspection is unavailable during reload");
    }
    const lifecycleEpoch = this.#lifecycleEpoch;
    const metadataRevision = this.#compileMetadataRevision;
    const runtimeRevision = this.#runtimeRevision;
    const request: Extract<RuntimeRequest, { type: "inspect" }> = { type: "inspect" };
    if (targets?.length) request.targets = [...targets];
    if (page) request.variablePage = [page.offset, page.limit, [...page.filters]];
    const response = await this.request(request);
    if (
      lifecycleEpoch !== this.#lifecycleEpoch ||
      metadataRevision !== this.#compileMetadataRevision ||
      runtimeRevision !== this.#runtimeRevision
    ) {
      throw new Error("runtime changed while inspection was pending");
    }
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "inspection")
      throw new Error(`unexpected response ${response.type}`);
    return {
      variables: new Map(response.variables),
      readOnlyVariables: new Set(response.readOnlyVariables ?? []),
      ...(response.hasMoreVariables !== undefined ? { hasMoreVariables: response.hasMoreVariables } : {}),
      mutationTargets: new Map(response.mutationTargets),
      ...(response.targetValues ? { targetValues: new Map(response.targetValues) } : {}),
      frames: response.frames.map(([function_, span]) => ({
        function: function_,
        span,
      })),
      sources: response.sources,
      sourceOrder: responseSourceOrder(response, response.sources.length),
      approximations: response.approximations,
      compileStats: this.#compileStats,
      skippedFunctions: this.#skippedFunctions,
      execution: {
        functions: response.execution.functions,
        builtins: response.execution.builtins,
        specialCapabilities: response.execution
          .specialCapabilities as SpecialCapability[],
      },
    };
  }

  #recordCompileMetadata(
    stats: CompileStats,
    skippedFunctions: readonly SkippedFunctionDiagnostic[],
  ): void {
    this.#compileStats = stats;
    this.#skippedFunctions = skippedFunctions;
    this.#compileMetadataRevision += 1;
    for (const skipped of skippedFunctions)
      for (const diagnostic of skipped.diagnostics)
        this.reportDiagnostic(diagnostic);
  }

  private reportDiagnostic(diagnostic: CompileDiagnostic): void {
    try {
      this.#onDiagnostic?.(diagnostic);
    } catch (error) {
      try {
        console.error("runtime diagnostic callback failed", error);
      } catch {}
    }
  }

  private reportLoad(stats: CompileStats, cacheHit: boolean, elapsedMs: number): void {
    try {
      this.#onLoadReport?.({ stats: { ...stats }, cacheHit, elapsedMs, skippedFunctions: this.#skippedFunctions });
    } catch (error) {
      try { console.error("runtime load report callback failed", error); } catch {}
    }
  }

  private async evaluate(expression: string): Promise<RuntimeValue> {
    this.ensureActive();
    this.ensureNotExiting("runtime evaluation");
    if (this.#pendingRestore) throw new Error("runtime evaluation is unavailable during restore");
    const lifecycleEpoch = this.#lifecycleEpoch;
    const runtimeRevision = this.#runtimeRevision;
    const response = await this.request({ type: "evaluate", expression });
    if (
      lifecycleEpoch !== this.#lifecycleEpoch ||
      runtimeRevision !== this.#runtimeRevision
    ) {
      throw new Error("runtime changed while evaluation was pending");
    }
    if (response.type === "error") throw new Error(response.message);
    if (response.type === "evaluationFailed") {
      const { code, message, span } = response.fault;
      throw new RuntimeEvaluationError(code, message, span);
    }
    if (response.type !== "evaluation") {
      throw new Error(`unexpected response ${response.type}`);
    }
    return response.value;
  }

  private async mutateVariables(
    changes: readonly (readonly [string, RuntimeValue])[],
  ): Promise<void> {
    this.ensureActive();
    this.ensureNotExiting("variable mutation");
    if (this.#state !== "waitingInput" && this.#state !== "paused" && this.#state !== "halted") {
      throw new Error(`variable mutation requires a stable input wait, debugger pause, or halted runtime, got ${this.#state}`);
    }
    const response = await this.request({
      type: "mutateVariables",
      changes: changes.map(([name, value]) => [name, value]),
    });
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "variablesMutated") {
      throw new Error(`unexpected response ${response.type}`);
    }
    this.#runtimeRevision += 1;
  }

  private async configureDebugger(
    breakpoints: readonly DebugBreakpoint[],
    restoreTransactionId?: bigint | number,
  ): Promise<readonly DebugBreakpointResolution[]> {
    this.ensureActive();
    this.ensureNotExiting("debugger configuration");
    const pending = this.#pendingRestore;
    if (pending && pending.transactionId !== restoreTransactionId) {
      throw new Error("runtime debugger is unavailable during restore");
    }
    if (restoreTransactionId !== undefined && (!pending || !pending.committed)) {
      throw new Error("restore transaction is not committed");
    }
    const epoch = this.#lifecycleEpoch;
    const response = await this.request({
      type: "debugConfigure",
      breakpoints: cloneDebugBreakpoints(breakpoints),
    });
    if (
      epoch !== this.#lifecycleEpoch ||
      this.#disposed ||
      this.#pendingRestore !== pending ||
      (pending && pending.transactionId !== restoreTransactionId)
    ) {
      throw new Error("runtime changed while debugger configuration was pending");
    }
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "debugConfigured") {
      throw new Error(`unexpected response ${response.type}`);
    }
    this.#debugBreakpoints = cloneDebugBreakpoints(breakpoints);
    return response.breakpoints;
  }

  private async debugCommand(command: DebugCommand): Promise<void> {
    this.ensureActive();
    this.ensureNotExiting("debugger command");
    if (this.#pendingRestore) throw new Error("runtime debugger is unavailable during restore");
    const epoch = this.#lifecycleEpoch;
    const state = this.#state;
    if (debuggerCommandRequiresPause(command, state)) {
      throw new Error(`debug ${command} requires a paused runtime, got ${state}`);
    }
    const response = await this.request({ type: "debugCommand", command });
    if (epoch !== this.#lifecycleEpoch || this.#disposed) {
      return;
    }
    if (response.type === "error") throw new Error(response.message);
    if (command !== "pause" && this.#state !== state) return;
    if (response.type !== "debugCommandAccepted") {
      throw new Error(`unexpected response ${response.type}`);
    }
    if (command !== "pause") {
      this.#state = "running";
      this.#debugPause = undefined;
      this.continueRunning();
    }
  }

  private invalidateHostVariables(reset = false): void {
    if (this.#state === "exiting" && !reset) return;
    this.#hostVariablesRevision += 1;
    this.#hostVariablesDirty = true;
    if (reset) this.#hostLineString = undefined;
  }

  private async initializeHostVariables(): Promise<void> {
    this.ensureNotExiting("host variable initialization");
    if (this.#pendingRestore) throw new Error("host variables are unavailable during restore");
    if (!this.#hostVariablesDirty) return;
    const epoch = this.#lifecycleEpoch;
    if (this.#hostVariablesSync?.epoch === epoch) return this.#hostVariablesSync.promise;
    const sync = { epoch, promise: this.flushHostVariables(epoch) };
    this.#hostVariablesSync = sync;
    try {
      await sync.promise;
    } finally {
      if (this.#hostVariablesSync === sync) this.#hostVariablesSync = null;
    }
  }

  private async flushHostVariables(epoch: number): Promise<void> {
    while (this.#hostVariablesDirty) {
      const revision = this.#hostVariablesRevision;
      const lineString = this.#hostLineOverride === undefined
        ? this.#hostBridge.lineString(this.#drawLinePattern)
        : this.#hostLineOverride ?? undefined;
      if (lineString !== undefined && lineString !== this.#hostLineString) {
        const response = await this.#transport.request({
          type: "initializeHostVariables",
          changes: [["DRAWLINESTR", { type: "string", value: lineString }]],
        });
        if (epoch !== this.#lifecycleEpoch || this.#disposed) {
          throw new DOMException("runtime changed during host variable synchronization", "AbortError");
        }
        if (response.type === "error") throw new Error(response.message);
        if (response.type !== "hostVariablesInitialized") {
          throw new Error(`unexpected response ${response.type}`);
        }
        this.#hostLineString = lineString;
      }
      this.#hostVariablesDirty = revision !== this.#hostVariablesRevision;
    }
  }

  private async startAsyncTask(
    functionName: string,
    arguments_: readonly RuntimeValue[],
    isCurrent?: () => boolean,
  ): Promise<AsyncTaskHandle> {
    this.ensureActive();
    this.ensureNotExiting("async task creation");
    if (this.#pendingRestore || this.#pendingReload || this.#lifecycleOperationEpoch !== null) throw new Error("runtime async task is unavailable during a transition");
    const start = this.startAsyncTaskSnapshot(functionName, arguments_, isCurrent);
    this.#asyncStarts.add(start);
    try {
      return await start;
    } finally {
      this.#asyncStarts.delete(start);
    }
  }

  private async startAsyncTaskSnapshot(
    functionName: string,
    arguments_: readonly RuntimeValue[],
    isCurrent?: () => boolean,
  ): Promise<AsyncTaskHandle> {
    const lifecycleEpoch = this.#lifecycleEpoch;
    const response = await this.request({ type: "snapshot" });
    if (
      lifecycleEpoch !== this.#lifecycleEpoch ||
      this.#disposed ||
      this.#lifecycleOperationEpoch !== null ||
      (isCurrent !== undefined && !isCurrent())
    ) {
      return cancelledAsyncTaskHandle();
    }
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "bytes")
      throw new Error(`unexpected response ${response.type}`);
    return this.#taskPool.submitOwned(response.data, functionName, arguments_);
  }

  private async startTrackedAsyncTask(
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): Promise<AsyncTaskHandle> {
    const epoch = this.#lifecycleEpoch;
    const task = await this.#asyncState.startTrackedTask(functionName, arguments_);
    void task.result.finally(() => {
      if (epoch !== this.#lifecycleEpoch || this.#disposed ||
        (this.#state !== "halted" && this.#state !== "faulted") ||
        this.#asyncState.hasDirectTasks() || this.#asyncState.hasManagedTasks() || !this.#sharedMemory.size) return;
      void this.clearSharedMemory().catch(error => console.error("shared memory cleanup failed", error));
    }).catch(() => undefined);
    return task;
  }

  private prepareReplayRollback(
    snapshot: Uint8Array,
    isCurrent: () => boolean,
  ): () => Promise<void> {
    const debugPause = this.#state === "paused" ? this.#debugPause : undefined;
    const breakpoints = cloneDebugBreakpoints(this.#debugBreakpoints);
    let used = false;
    return async () => {
      if (used) throw new Error("replay rollback is already consumed");
      used = true;
      if (this.#disposed || !isCurrent()) {
        throw new Error("runtime changed while replay rollback was pending");
      }
      await this.restore(snapshot, { isCurrent, debugPause, breakpoints });
    };
  }

  async stop(): Promise<void> {
    if (this.#disposed) return;
    const lifecycle = this.beginRuntimeOperation("reset");
    return this.finishLifecycleOperation(
      lifecycle,
      this.enqueueOperation(
        lifecycle.operation,
        async () => {
          await lifecycle.drained;
          const response = await this.request({ type: "stop" });
          if (lifecycle.epoch !== this.#lifecycleEpoch) return;
          this.expect(response, "stopped");
          this.clearAsyncTaskHistory();
        },
        undefined,
      ),
    );
  }

  dispose(): Promise<void> {
    if (this.#disposed) return this.#hostBridge.dispose();
    this.#disposed = true;
    this.invalidateSelectionPause();
    this.#pendingRestore = null;
    void this.#pendingReload?.inputPause.resume();
    this.#pendingReload = null;
    this.finishRestoreWait();
    this.beginOperation();
    this.invalidateLifecycle();
    this.invalidateHostMutations();
    this.clearDeferredArtifact();
    this.clearInputWait();
    this.#pendingPrimitiveInput = null;
    this.cancelAsyncTasks();
    this.#sharedMemory.clear();
    this.#transport.dispose();
    this.#taskPool.dispose();
    runtimeInternals.delete(this);
    this.#state = "idle";
    return this.#hostBridge.dispose();
  }

  private async request(request: RuntimeRequest, graphicsRead?: GraphicsReadCache): Promise<RuntimeResponse> {
    if (this.#hostVariablesDirty) {
      switch (request.type) {
        case "run":
        case "input":
        case "primitiveInput":
        case "timeout":
        case "hostResponse":
        case "evaluate":
        case "inspect":
        case "snapshot": {
          const epoch = this.#lifecycleEpoch;
          const inputEpoch = this.#inputEpoch;
          do {
            await this.initializeHostVariables();
            if (epoch !== this.#lifecycleEpoch || inputEpoch !== this.#inputEpoch || this.#disposed) {
              throw new DOMException("runtime changed during host variable synchronization", "AbortError");
            }
          } while (this.#hostVariablesDirty);
          break;
        }
      }
    }
    switch (request.type) {
      case "run":
      case "input":
      case "primitiveInput":
      case "timeout":
      case "hostResponse": {
        if (this.#hostLineString !== undefined && this.#hooks.beforeExecution) {
          const epoch = this.#lifecycleEpoch;
          this.#hooks.beforeExecution(this.#hostLineString);
          if (epoch !== this.#lifecycleEpoch || this.#disposed) {
            throw new DOMException("runtime changed before execution", "AbortError");
          }
        }
        break;
      }
    }
    const cacheGraphics = (request.type === "run" || (request.type === "hostResponse" && graphicsRead !== undefined)) && this.#canCacheGraphics();
    const epoch = this.#lifecycleEpoch;
    const response = await this.#transport.request(request, {
      cacheGraphics,
      saveFiles: this.#hooks.useSaveFiles?.() === true,
      ...(cacheGraphics && graphicsRead ? { graphicsRead } : {}),
      onExchanges: async (exchanges) => {
        if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
        for (const [hostRequest, hostResponse] of exchanges) {
          if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
          if (this.#hostLineString !== undefined && this.#hooks.beforeExecution) {
            this.#hooks.beforeExecution(this.#hostLineString);
            if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
          }
          this.#hostBridge.noteCachedHostExchange();
          try {
            const exchange = this.#hooks.hostExchange?.(hostRequest, hostResponse);
            if (exchange) await exchange;
          }
          catch (error) { console.error("runtime host exchange callback failed", error); }
        }
      },
    });
    if (response.type === "event" && response.event.type === "outputBatch" &&
      epoch === this.#lifecycleEpoch && !this.#disposed) {
      try {
        const output = this.#hooks.beforeOutput?.(response.event);
        if (output) await output;
      } catch (error) {
        if (epoch === this.#lifecycleEpoch && !this.#disposed) console.error("runtime output callback failed", error);
      }
    }
    return response;
  }

  private async requestStreamed(
    operation: number,
    request: RuntimeRequest,
    sources: readonly string[],
    timing?: LaunchTiming,
  ): Promise<RuntimeResponse> {
    this.#compileProgressOperation = operation;
    try {
      return await this.#transport.requestStreamed(request, sources, timing);
    } finally {
      if (this.#compileProgressOperation === operation) {
        this.#compileProgressOperation = null;
      }
    }
  }

  private handleEvent(event: VmEvent, terminalReady = false): void {
    const epoch = this.#lifecycleEpoch;
    if (!terminalReady && (event.type === "halt" || event.type === "fault") &&
      (this.#asyncState.hasManagedTasks() || (this.#sharedMemory.size > 0 && !this.#asyncState.hasDirectTasks()))) {
      this.#state = event.type === "halt" ? "halted" : "faulted";
      this.#terminalDrain = this.finishTerminalEvent(event, epoch);
      return;
    }
    if (event.type !== "hostRequest") this.#hostBridge.clearWait();
    switch (event.type) {
      case "needInput":
        this.#state = "waitingInput";
        this.#inputEvent = event;
        this.#inputGeneration = event.generation;
        this.#inputKind = event.kind;
        this.#inputAccepted = event.acceptInput;
        if (event.timeoutMs !== null) {
          this.#inputDeadline = performance.now() + event.timeoutMs;
        }
        break;
      case "halt":
        this.#state = "halted";
        break;
      case "quit":
        this.#state = "exiting";
        this.clearInputWait();
        this.#pendingPrimitiveInput = null;
        this.clearDeferredArtifact();
        this.cancelAsyncTasks();
        this.#hostBridge.clearWait();
        break;
      case "fault":
        this.clearInputWait();
        this.#pendingPrimitiveInput = null;
        this.#state = "faulted";
        break;
      case "hostRequest":
        this.#state = "waitingHost";
        this.#hostBridge.setWait(epoch, event.id, event.request);
        break;
      case "debugPause":
        this.#state = "paused";
        this.#debugPause = structuredClone(event);
        break;
      default:
        break;
    }
    try {
      this.#onEvent?.(event);
    } catch (error) {
      console.error("runtime event callback failed", error);
    }
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    switch (event.type) {
      case "needInput":
        if (
          this.#state !== "waitingInput" ||
          this.#inputEvent !== event ||
          String(this.#inputGeneration) !== String(event.generation)
        ) {
          return;
        }
        if (event.timeoutMs !== null) {
          if (this.#selectionPause && !this.#selectionPause.invalidated) {
            this.markSelectionPauseReady();
          } else {
            this.scheduleInputTimeout(event.generation);
          }
        }
        this.scheduleDeferredArtifact();
        if (event.kind === "primitiveMouseKey") {
          const generation = event.generation;
          queueMicrotask(() => this.flushPendingPrimitiveInput(generation));
        } else this.#pendingPrimitiveInput = null;
        break;
      case "halt":
        if (this.#state !== "halted") return;
        this.scheduleDeferredArtifact();
        break;
      case "hostRequest":
        this.#hostBridge.handleHostRequest(epoch, event.id, event.request);
        break;
      default:
        break;
    }
  }

  private async finishTerminalEvent(event: Extract<VmEvent, { type: "halt" | "fault" }>, epoch: number): Promise<void> {
    await this.#asyncState.cancelManagedAndWait();
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    if (this.#sharedMemory.size > 0 && !this.#asyncState.hasDirectTasks()) {
      try { await this.clearSharedMemory(); }
      catch (error) { console.error("shared memory cleanup failed", error); }
    }
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    this.handleEvent(event, true);
  }

  private expect<T extends RuntimeResponse["type"]>(
    response: RuntimeResponse,
    type: T,
  ): asserts response is Extract<RuntimeResponse, { type: T }> {
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== type)
      throw new Error(`expected ${type}, received ${response.type}`);
  }

  private ensureActive(): void {
    if (this.#disposed) throw new Error("runtime disposed");
    if (this.#transportFailure) throw this.#transportFailure;
  }

  private ensureNotExiting(operation: string): void {
    if (this.#state === "exiting") {
      throw new Error(`${operation} is unavailable after a quit request`);
    }
  }

  private canWriteArtifact(context: DeferredArtifact): boolean {
    if (this.#selectionPause || this.#pendingReload) return false;
    if (this.#state === "halted") return true;
    if (this.#state !== "waitingInput" || !this.#inputEvent) return false;
    if (this.#inputEvent.timeoutMs === null) return true;
    // Leave time for a slower part and dispatch of the timeout itself.
    return this.#inputDeadline !== null &&
      this.#inputDeadline - performance.now() > Math.max(100, context.longestRequestMs * 2);
  }

  private scheduleDeferredArtifact(): void {
    if (
      !this.#artifactContext || !this.canWriteArtifact(this.#artifactContext) ||
      this.#artifactTimer !== null ||
      this.#artifactPending ||
      this.#artifactContext.signal.aborted ||
      this.#disposed
    ) {
      return;
    }
    const context = this.#artifactContext;
    const delay = this.#inputDeadline === null ? 1_000 : Math.min(1_000, (this.#inputDeadline - performance.now()) / 3);
    this.#artifactTimer = globalThis.setTimeout(() => {
      this.#artifactTimer = null;
      void this.persistDeferredArtifact(context);
    }, delay);
  }

  private async persistDeferredArtifact(
    context: DeferredArtifact,
  ): Promise<void> {
    if (this.#artifactContext !== context || this.#disposed || context.signal.aborted) return;
    this.#artifactPending = true;
    try {
      while (this.canWriteArtifact(context)) {
        const started = performance.now();
        const response = await this.request({
          type: "artifact",
          cacheIdentity: context.cacheKey,
          part: context.parts.length,
        });
        if (this.#artifactContext !== context || this.#disposed || context.signal.aborted) return;
        context.longestRequestMs = Math.max(context.longestRequestMs, performance.now() - started);
        if (response.type !== "bytes") throw new Error("Cannot serialize the program cache");
        if (!response.data.byteLength) {
          const artifact = new Blob(context.parts);
          await this.#compileCache.put(context.cacheKey, artifact, context.signal);
          if (this.#artifactContext !== context || this.#disposed || context.signal.aborted) return;
          this.#taskPool.promoteArtifact({ type: "loadArtifact", cacheIdentity: context.cacheKey, artifact });
          this.#artifactContext = null;
          return;
        }
        context.bytes += response.data.byteLength;
        if (context.bytes > context.limit) {
          this.#artifactContext = null;
          return;
        }
        context.parts.push(new Blob([response.data as Uint8Array<ArrayBuffer>]));
      }
    } catch {
      if (this.#artifactContext === context) this.#artifactContext = null;
    } finally {
      this.#artifactPending = false;
      this.scheduleDeferredArtifact();
    }
  }

  private cancelArtifactTimer(): void {
    if (this.#artifactTimer === null) return;
    clearTimeout(this.#artifactTimer);
    this.#artifactTimer = null;
  }

  private clearDeferredArtifact(): void {
    this.cancelArtifactTimer();
    this.#artifactContext = null;
  }

  private async expireInput(generation: bigint | number): Promise<void> {
    if (
      this.#state !== "waitingInput" ||
      this.#inputGeneration === null ||
      String(this.#inputGeneration) !== String(generation)
    ) {
      return;
    }
    this.clearInputWait();
    const epoch = this.#inputEpoch;
    const lifecycleEpoch = this.#lifecycleEpoch;
    this.#state = "running";
    try {
      const response = await this.request({ type: "timeout", generation });
      if (this.#inputEpoch !== epoch || this.#state !== "running") return;
      this.resumeFromResponse(response);
    } catch (error) {
      if (this.#inputEpoch !== epoch) return;
      this.failRuntime(error, lifecycleEpoch);
    }
  }

  private clearAsyncTaskHistory(): void {
    this.#asyncState.clearHistory();
  }

  private encodeSnapshot(runtime: Uint8Array): Uint8Array {
    return this.#asyncState.encodeSnapshot(
      runtime,
      this.inputTimeoutRemaining(),
      this.#hostBridge.timePoint(),
    );
  }

  private restoreAsyncTaskHistory(snapshot: RuntimeSnapshotAsync): void {
    this.#asyncState.restoreSnapshot(snapshot);
  }

  private assertSnapshotable(): void {
    this.#asyncState.assertSnapshotable(this.#sharedMemory.size);
  }

  private snapshotToken(): number {
    this.ensureNotExiting("runtime snapshot");
    if (this.#pendingRestore || this.#pendingReload) throw new Error("runtime snapshot is unavailable during a transition");
    this.assertSnapshotable();
    return this.#runtimeRevision;
  }

  private assertSnapshotCurrent(token: number): void {
    this.ensureNotExiting("runtime snapshot");
    if (this.#pendingRestore || this.#pendingReload) throw new Error("runtime snapshot is unavailable during a transition");
    this.assertSnapshotable();
    if (token !== this.#runtimeRevision) {
      throw new Error("runtime changed while snapshot was pending");
    }
  }

  private async clearSharedMemory(): Promise<void> {
    this.#sharedMemory.clear();
    await this.#taskPool.refreshSharedMemory(true);
  }

  private prepareQuickSnapshot(): () => void {
    if (this.#quickSnapshotTimeoutRemaining !== undefined) {
      throw new Error("quick snapshot is already pending");
    }
    if (
      this.#state !== "ready" &&
      this.#state !== "waitingInput" &&
      this.#state !== "paused" &&
      this.#state !== "halted"
    ) {
      throw new Error(
        `quick snapshot requires a stable runtime, got ${this.#state}`,
      );
    }
    this.assertSnapshotable();
    const inputEpoch = this.#inputEpoch;
    const inputGeneration = this.#inputGeneration;
    const lifecycleEpoch = this.#lifecycleEpoch;
    const timeoutRemaining = this.suspendQuickSnapshotTimer();
    this.#quickSnapshotTimeoutRemaining = timeoutRemaining;
    this.#quickSnapshotInputEpoch = inputEpoch;
    this.#quickSnapshotLifecycleEpoch = lifecycleEpoch;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (
        this.#lifecycleEpoch !== lifecycleEpoch ||
        this.#inputEpoch !== inputEpoch ||
        this.#inputGeneration !== inputGeneration
      ) {
        this.#quickSnapshotTimeoutRemaining = undefined;
        this.#quickSnapshotInputEpoch = undefined;
        this.#quickSnapshotLifecycleEpoch = undefined;
        return;
      }
      this.#quickSnapshotTimeoutRemaining = undefined;
      this.#quickSnapshotInputEpoch = undefined;
      this.#quickSnapshotLifecycleEpoch = undefined;
      this.resumeInputTimer(timeoutRemaining);
    };
  }

  private cancelAsyncTasks(): void {
    this.#asyncState.cancelAll();
  }

  private resumeFromResponse(response: RuntimeResponse): void {
    if (response.type === "error") {
      this.#state = "faulted";
      throw new Error(response.message);
    }
    if (response.type !== "event") {
      this.#state = "faulted";
      throw new Error(`unexpected response ${response.type}`);
    }
    this.handleEvent(response.event);
    if (this.#selectionPause) {
      this.markSelectionPauseReady();
      return;
    }
    if (this.#state === "running") this.continueRunning();
  }

  private continueRunning(): void {
    if (this.#selectionPause) {
      this.markSelectionPauseReady();
      return;
    }
    const epoch = this.#lifecycleEpoch;
    void this.start().catch((error: unknown) => {
      this.failRuntime(error, epoch);
    });
  }

  private clearInputWait(): void {
    this.#inputEpoch += 1;
    this.#runtimeRevision += 1;
    if (this.#inputTimer !== null) globalThis.clearTimeout(this.#inputTimer);
    this.#inputTimer = null;
    this.#inputTimerHold = null;
    this.#inputDeadline = null;
    this.#inputGeneration = null;
    this.#inputKind = null;
    this.#inputEvent = null;
    this.#inputAccepted = false;
  }

  private ownsInputSubmission(lifecycleEpoch: number, inputEpoch: number): boolean {
    return (
      !this.#disposed &&
      this.#lifecycleEpoch === lifecycleEpoch &&
      this.#inputEpoch === inputEpoch &&
      this.#state === "running"
    );
  }

  private invalidateLifecycle(preserveSelectionRun = false): number {
    this.#lifecycleEpoch += 1;
    this.#faultEpoch = null;
    this.#debugPause = undefined;
    this.#runtimeRevision += 1;
    this.#hostBridge.invalidateLifecycle();
    const pause = this.#selectionPause;
    if (pause && !pause.invalidated) {
      const timeoutRemaining = pause.advanceDeadline !== null
        ? Math.max(0, pause.advanceDeadline - performance.now())
        : pause.inputCaptured ? this.inputTimeoutRemaining() : pause.timeoutRemaining;
      pause.inputCaptured = false;
      pause.timeoutRemaining = timeoutRemaining;
      pause.inputEpoch = this.#inputEpoch;
      pause.inputGeneration = this.#inputGeneration;
      pause.wasRunning = preserveSelectionRun && pause.wasRunning;
      if (!pause.readySettled) {
        const drive = this.#drive;
        if (drive) {
          void drive.promise.then(
            () => this.markSelectionPauseReady(),
            () => this.markSelectionPauseReady(),
          );
        } else if (this.#state !== "waitingHost") {
          this.markSelectionPauseReady();
        }
      }
    }
    return this.#lifecycleEpoch;
  }

  private finishLifecycleOperation<T>(
    lifecycle: RuntimeOperation,
    operation: Promise<T>,
  ): Promise<T> {
    return operation.finally(() => {
      if (lifecycle.epoch === this.#lifecycleEpoch) {
        this.#lifecycleOperationEpoch = null;
        this.markSelectionPauseReady();
      }
    });
  }

  private invalidateHostMutations(): void {
    this.#hostBridge.invalidateMutations();
  }

  private failRuntime(error: unknown, epoch: number, code = "E_RUNTIME_TRANSPORT"): void {
    if (this.#disposed || epoch !== this.#lifecycleEpoch || this.#faultEpoch === epoch) return;
    this.#faultEpoch = epoch;
    this.invalidateSelectionPause(true);
    this.#pendingRestore = null;
    this.finishRestoreWait();
    this.clearInputWait();
    this.#hostBridge.clearWait();
    this.#state = "faulted";
    this.handleEvent({
      type: "fault",
      fault: {
        code,
        message: error instanceof Error ? error.message : String(error),
        span: { source: 0, line: 0, column: 0, length: 0 },
        function: null,
        frames: [],
        variable: null,
        indices: [],
      },
    });
    this.markSelectionPauseReady();
  }

  private beginRestoreWait(): void {
    if (this.#resolveRestoreSettled) return;
    this.#restoreSettled = new Promise<void>((resolve) => {
      this.#resolveRestoreSettled = resolve;
    });
  }

  private finishRestoreWait(): void {
    const resolve = this.#resolveRestoreSettled;
    this.#resolveRestoreSettled = null;
    this.#restoreSettled = Promise.resolve();
    resolve?.();
  }

  private pauseForSelection(): RuntimeSelectionPause {
    this.ensureActive();
    if (this.#selectionPause) {
      const state = this.#selectionPause;
      if (state.resumePromise) {
        state.resumeGeneration += 1;
        state.resumePromise = null;
      }
      return this.acquirePauseLease(state);
    }
    const inputEpoch = this.#inputEpoch;
    const inputGeneration = this.#inputGeneration;
    const timeoutRemaining = this.#state === "waitingInput"
      ? this.suspendInputTimer()
      : null;
    const drivePendingAtPause = this.#driveActive && this.#state === "ready";
    const wasRunning = this.#state === "running" || this.#state === "waitingHost" || drivePendingAtPause;
    let resolveReady!: () => void;
    const ready = new Promise<void>((resolve) => {
      resolveReady = resolve;
    });
    const state = {} as RuntimeSelectionPauseState;
    state.resetReadyForReplacement = () => {
      let resolve!: () => void;
      state.readyForReplacement = new Promise<void>((nextResolve) => {
        resolve = nextResolve;
      });
      state.resolveReadyForReplacement = resolve;
      state.readyForReplacementSettled = false;
    };
    state.resetReadyForReplacement();
    const resume = (): Promise<void> => {
      if (state.resumePromise) return state.resumePromise;
      const generation = ++state.resumeGeneration;
      state.resumePromise = (async () => {
        for (;;) {
          const restore = this.#restoreSettled;
          const operation = this.#operationTail;
          await restore;
          await operation.catch(() => undefined);
          if (
            !this.#pendingRestore && !this.#pendingReload &&
            restore === this.#restoreSettled &&
            operation === this.#operationTail
          ) break;
        }
        if (state.resumeGeneration !== generation) return;
        if (this.#selectionPause !== state) return;
        this.stopPauseClock(state);
        this.#selectionPause = null;
        if (!state.readySettled) {
          state.readySettled = true;
          state.resolveReady();
        }
        state.resolveReadyOrHost("ready");
        if (!state.readyForReplacementSettled) {
          state.readyForReplacementSettled = true;
          state.resolveReadyForReplacement();
        }
        if (state.invalidated || this.#disposed) return;
        if (
          this.#inputEpoch === state.inputEpoch &&
          this.#inputGeneration === state.inputGeneration
        ) {
          this.resumeInputTimer(state.timeoutRemaining);
        }
        if (state.wasRunning && this.#state === "ready") {
          void this.start().catch((error: unknown) => this.failRuntime(error, this.#lifecycleEpoch));
        }
        this.scheduleDeferredArtifact();
      })();
      return state.resumePromise!;
    };
    state.inputEpoch = inputEpoch;
    state.inputGeneration = inputGeneration;
    state.timeoutRemaining = timeoutRemaining;
    state.inputCaptured = this.#state === "waitingInput";
    state.wasRunning = wasRunning;
    state.ready = ready;
    state.resolveReady = resolveReady;
    state.readyOrHost = new Promise((resolve) => { state.resolveReadyOrHost = resolve; });
    state.leases = 0;
    state.advancingLeases = 0;
    state.advanceDeadline = null;
    state.resume = resume;
    state.readySettled = false;
    state.readyForReplacementSettled = false;
    state.resumePromise = null;
    state.resumeGeneration = 0;
    state.invalidated = false;
    this.#selectionPause = state;
    this.cancelArtifactTimer();
    if (drivePendingAtPause) {
      void this.#drive?.promise.then(
        () => this.markSelectionPauseReady(),
        () => this.markSelectionPauseReady(),
      );
    } else if (this.#state !== "running") {
      this.markSelectionPauseReady();
    }
    return this.acquirePauseLease(state);
  }

  private acquirePauseLease(state: RuntimeSelectionPauseState): RuntimeSelectionPause {
    this.stopPauseClock(state);
    state.leases += 1;
    this.startPauseClock(state);
    let advancing = false;
    let released: Promise<void> | null = null;
    return {
      ready: state.ready,
      readyOrHost: state.readyOrHost,
      get readyForReplacement() {
        return state.readyForReplacement;
      },
      replacementRevision: () => this.#hostBridge.hostMutationRevision(),
      canReplace: () => this.#state !== "waitingHost" || this.#hostBridge.hostWaitAllowsSelectionReplacement(),
      advanceTimeout: () => {
        if (released || advancing || state.invalidated || this.#selectionPause !== state) return;
        this.stopPauseClock(state);
        advancing = true;
        state.advancingLeases += 1;
        this.startPauseClock(state);
      },
      freezeTimeout: () => {
        if (released || !advancing || state.invalidated || this.#selectionPause !== state) return;
        this.stopPauseClock(state);
        advancing = false;
        state.advancingLeases -= 1;
        this.startPauseClock(state);
      },
      resume: () => {
        if (released) return released;
        const deadline = state.advanceDeadline;
        this.stopPauseClock(state);
        state.leases -= 1;
        if (advancing) state.advancingLeases -= 1;
        this.startPauseClock(state);
        // Final release can still wait for queued operations.
        if (state.leases === 0 && advancing && deadline !== null) state.advanceDeadline = deadline;
        released = state.leases === 0 ? state.resume() : Promise.resolve();
        return released;
      },
    };
  }

  private stopPauseClock(state: RuntimeSelectionPauseState): void {
    if (state.advanceDeadline === null) return;
    state.timeoutRemaining = Math.max(0, state.advanceDeadline - performance.now());
    state.advanceDeadline = null;
  }

  private startPauseClock(state: RuntimeSelectionPauseState): void {
    if (!state.invalidated && state.advanceDeadline === null &&
      state.advancingLeases > 0 && state.advancingLeases === state.leases && state.timeoutRemaining !== null) {
      state.advanceDeadline = performance.now() + state.timeoutRemaining;
    }
  }

  private markSelectionPauseReady(): void {
    const state = this.#selectionPause;
    if (!state) return;
    if (this.#state === "waitingHost") {
      state.resolveReadyOrHost("waitingHost");
      if (!this.#hostBridge.hostWaitAllowsSelectionReplacement()) {
        if (state.readyForReplacementSettled) state.resetReadyForReplacement();
        return;
      }
      if (!state.readyForReplacementSettled) {
        state.readyForReplacementSettled = true;
        state.resolveReadyForReplacement();
      }
      return;
    }
    if (
      this.#state === "waitingInput" &&
      (!state.inputCaptured ||
        state.inputGeneration !== this.#inputGeneration ||
        this.#inputDeadline !== null)
    ) {
      state.inputEpoch = this.#inputEpoch;
      state.inputGeneration = this.#inputGeneration;
      this.stopPauseClock(state);
      const limit = state.timeoutRemaining;
      const remaining = this.suspendInputTimer();
      state.timeoutRemaining = state.advancingLeases > 0 && limit !== null && remaining !== null
        ? Math.min(limit, remaining) : remaining;
      state.inputCaptured = true;
      this.startPauseClock(state);
    }
    if (this.#state === "running") {
      state.wasRunning = true;
      this.#state = "ready";
    }
    state.resolveReadyOrHost("ready");
    if (!state.readyForReplacementSettled) {
      state.readyForReplacementSettled = true;
      state.resolveReadyForReplacement();
    }
    if (state.readySettled) return;
    state.readySettled = true;
    state.resolveReady();
  }

  private invalidateSelectionPause(retain = false): void {
    const state = this.#selectionPause;
    if (!state) return;
    state.invalidated = true;
    if (!state.readySettled) {
      state.readySettled = true;
      state.resolveReady();
    }
    state.resolveReadyOrHost("ready");
    if (!state.readyForReplacementSettled) {
      state.readyForReplacementSettled = true;
      state.resolveReadyForReplacement();
    }
    if (!retain) this.#selectionPause = null;
  }

  private beginOperation(cache: "reset" | "preserve" = "reset"): number {
    this.#transport.cancelCompile();
    if (cache === "reset") {
      this.#cacheAbortController.abort();
      this.#cacheAbortController = new AbortController();
    }
    this.#operationEpoch += 1;
    return this.#operationEpoch;
  }

  private beginRuntimeOperation(mode: "reset" | "restore"): RuntimeOperation {
    const restoring = mode === "restore";
    this.#lifecycleOperationEpoch = this.#lifecycleEpoch + 1;
    const pendingReload = this.#pendingReload;
    this.#pendingReload = null;
    const abortedReload = pendingReload?.workerId !== null && pendingReload?.workerId !== undefined
      ? this.request({ type: "reloadAbort", transactionId: pendingReload.workerId }).then(() => undefined)
      : Promise.resolve();
    this.cancelAsyncTasks();
    const cancelledTasks = Promise.allSettled([...this.#asyncStarts]).then(() => this.#taskPool.cancelAllAndWait());
    pendingReload?.pause?.resume();
    void pendingReload?.inputPause.resume();
    const pendingRestore = restoring ? null : this.#pendingRestore;
    const abortedRestore = pendingRestore?.transactionId
      ? this.request({ type: "restoreAbort", transactionId: pendingRestore.transactionId }).then(() => undefined)
      : Promise.resolve();
    if (!restoring) {
      this.#pendingRestore = null;
      this.finishRestoreWait();
    }
    if (restoring) this.cancelAsyncTasks();
    const operation = this.beginOperation(restoring ? "preserve" : "reset");
    const cacheSignal = this.#cacheAbortController.signal;
    const epoch = this.invalidateLifecycle(restoring);
    this.invalidateHostMutations();
    if (!restoring) this.#state = "idle";
    this.clearInputWait();
    if (!restoring) {
      this.clearDeferredArtifact();
      this.cancelAsyncTasks();
    }
    this.#pendingPrimitiveInput = null;
    if (restoring) this.#state = "idle";
    const clearedSharedMemory = cancelledTasks.then(() => this.clearSharedMemory());
    const drainedHostMutations = this.#hostBridge.drainMutations();
    const drainedHostWaits = this.#hostBridge.drainWaits();
    return {
      operation,
      epoch,
      cacheSignal,
      drained: Promise.all([abortedRestore, abortedReload, clearedSharedMemory, drainedHostMutations, drainedHostWaits]).then(() => undefined),
    };
  }

  private enqueueOperation<T>(
    operation: number,
    run: () => Promise<T>,
    stale: T,
  ): Promise<T> {
    const result = this.#operationTail.catch(() => undefined).then(async () => {
      if (!this.ownsOperation(operation)) return stale;
      try {
        return await run();
      } catch (error) {
        if (!this.ownsOperation(operation) && isAbortError(error)) return stale;
        throw error;
      }
    });
    this.#operationTail = result.then(
      () => undefined,
      () => undefined,
    );
    return result;
  }

  private ownsOperation(operation: number): boolean {
    return !this.#disposed && this.#operationEpoch === operation;
  }

  private suspendInputTimer(): number | null {
    const remaining = this.inputTimeoutRemaining();
    if (this.#inputTimer !== null) globalThis.clearTimeout(this.#inputTimer);
    this.#inputTimer = null;
    this.#inputDeadline = null;
    return remaining;
  }

  private suspendQuickSnapshotTimer(): number | null {
    const remaining = this.inputTimeoutRemaining();
    if (this.#inputTimer !== null) globalThis.clearTimeout(this.#inputTimer);
    this.#inputTimer = null;
    return remaining;
  }

  private holdInputTimer(): () => void {
    const event = this.#inputEvent;
    if (this.#state !== "waitingInput" || !event) return () => {};
    let hold = this.#inputTimerHold;
    if (!hold || hold.event !== event || hold.lifecycleEpoch !== this.#lifecycleEpoch || hold.inputEpoch !== this.#inputEpoch) {
      hold = { event, lifecycleEpoch: this.#lifecycleEpoch, inputEpoch: this.#inputEpoch, count: 0 };
      this.#inputTimerHold = hold;
    }
    hold.count += 1;
    this.suspendQuickSnapshotTimer();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      hold.count -= 1;
      if (this.#inputTimerHold !== hold || hold.count !== 0) return;
      this.#inputTimerHold = null;
      if (!this.#disposed && hold.lifecycleEpoch === this.#lifecycleEpoch && hold.inputEpoch === this.#inputEpoch &&
        this.#state === "waitingInput" && this.#inputEvent === event && this.#inputGeneration !== null) {
        this.scheduleInputTimeout(this.#inputGeneration);
      }
    };
  }

  private inputTimeoutRemaining(): number | null {
    const pause = this.#selectionPause;
    if (
      pause &&
      !pause.invalidated &&
      pause.inputCaptured &&
      this.#state === "waitingInput" &&
      this.#inputEpoch === pause.inputEpoch &&
      this.#inputGeneration === pause.inputGeneration &&
      this.#inputDeadline === null
    ) {
      return pause.advanceDeadline === null ? pause.timeoutRemaining : Math.max(0, pause.advanceDeadline - performance.now());
    }
    if (
      this.#quickSnapshotLifecycleEpoch === this.#lifecycleEpoch &&
      this.#quickSnapshotInputEpoch === this.#inputEpoch &&
      this.#quickSnapshotTimeoutRemaining !== undefined
    ) return this.#quickSnapshotTimeoutRemaining;
    return this.#inputDeadline === null
      ? null
      : Math.max(0, this.#inputDeadline - performance.now());
  }

  private resumeInputTimer(remaining: number | null): void {
    const pause = this.#selectionPause;
    if (pause && !pause.invalidated && this.#state === "waitingInput") {
      this.stopPauseClock(pause);
      if (pause.advancingLeases > 0 && pause.timeoutRemaining !== null && remaining !== null) {
        remaining = Math.min(remaining, pause.timeoutRemaining);
      }
      if (this.#inputTimer !== null) globalThis.clearTimeout(this.#inputTimer);
      this.#inputTimer = null;
      this.#inputDeadline = null;
      pause.inputEpoch = this.#inputEpoch;
      pause.inputGeneration = this.#inputGeneration;
      pause.timeoutRemaining = remaining;
      pause.inputCaptured = true;
      this.startPauseClock(pause);
      return;
    }
    if (
      remaining === null ||
      this.#state !== "waitingInput" ||
      this.#inputGeneration === null
    ) {
      return;
    }
    const generation = this.#inputGeneration;
    this.#inputDeadline = performance.now() + remaining;
    this.scheduleInputTimeout(generation);
  }

  private scheduleInputTimeout(generation: bigint | number): void {
    if (this.#inputTimerHold?.count ||
      (this.#quickSnapshotLifecycleEpoch === this.#lifecycleEpoch && this.#quickSnapshotInputEpoch === this.#inputEpoch &&
        this.#quickSnapshotTimeoutRemaining !== undefined)) return;
    const deadline = this.#inputDeadline;
    if (deadline === null) return;
    const tick = (): void => {
      this.#inputTimer = null;
      if (this.#inputDeadline !== deadline) return;
      const remaining = deadline - performance.now();
      if (remaining > 0) {
        this.#inputTimer = globalThis.setTimeout(
          tick,
          Math.min(remaining, MAX_TIMER_DELAY_MS),
        );
        return;
      }
      void this.expireInput(generation);
    };
    this.#inputTimer = globalThis.setTimeout(
      tick,
      Math.min(Math.max(0, deadline - performance.now()), MAX_TIMER_DELAY_MS),
    );
  }

  private async restore(data: Uint8Array, replayRollback?: {
    isCurrent: () => boolean;
    debugPause: Extract<VmEvent, { type: "debugPause" }> | undefined;
    breakpoints: readonly DebugBreakpoint[];
  }): Promise<void> {
    this.ensureActive();
    if (!replayRollback) {
      this.ensureNotExiting("runtime restore");
    } else if (!replayRollback.isCurrent()) {
      throw new Error("runtime changed while replay rollback was pending");
    }
    if (this.#pendingRestore || this.#pendingReload) throw new Error("runtime transition is already pending");
    const snapshot = decodeRuntimeSnapshot(data);
    const lifecycle = this.beginRuntimeOperation("restore");
    return this.finishLifecycleOperation(
      lifecycle,
      this.enqueueOperation(
        lifecycle.operation,
        async () => {
          await lifecycle.drained;
          const response = await this.request({
            type: "restore",
            data: snapshot.runtime,
            ...(replayRollback?.debugPause ? { debugPause: replayRollback.debugPause } : {}),
          });
          if (lifecycle.epoch !== this.#lifecycleEpoch || this.#disposed) return;
          if (response.type === "error") {
            this.#state = "faulted";
            throw new Error(response.message);
          }
          if (response.type !== "restored") {
            this.#state = "faulted";
            throw new Error(`unexpected response ${response.type}`);
          }
          this.restoreAsyncTaskHistory(snapshot.async);
          if (replayRollback) this.#debugBreakpoints = replayRollback.breakpoints;
          if (snapshot.timePoint !== null) this.#hostBridge.restoreTimePoint(snapshot.timePoint);
          await this.restoreEvent(response.event, lifecycle.epoch, snapshot.inputTimeoutRemaining);
        },
        undefined,
      ),
    );
  }

  private async prepareRestore(data: Uint8Array): Promise<RuntimeRestoreTransactionState> {
    await this.#terminalDrain;
    this.ensureActive();
    this.ensureNotExiting("runtime restore");
    if (this.#pendingRestore || this.#pendingReload) throw new Error("runtime transition is already pending");
    if (
      this.#state !== "ready" &&
      this.#state !== "waitingInput" &&
      this.#state !== "paused" &&
      this.#state !== "halted" &&
      !(this.#state === "faulted" && this.#faultEpoch !== this.#lifecycleEpoch)
    ) throw new Error(`restore requires a stable runtime, got ${this.#state}`);
    this.assertSnapshotable();
    const snapshot = decodeRuntimeSnapshot(data);
    const previousState = this.#state;
    const lifecycleEpoch = this.#lifecycleEpoch;
    const inputEpoch = this.#inputEpoch;
    const previousAsync = this.#asyncState.snapshotState();
    const previousBreakpoints = cloneDebugBreakpoints(this.#debugBreakpoints);
    const previousTimePoint = this.#hostBridge.timePoint();
    const timeoutRemaining = this.suspendQuickSnapshotTimer();
    this.#state = "reloading";
    const pending: RuntimeRestoreTransactionState = {
      snapshot,
      lifecycleEpoch,
      inputEpoch,
      previousState,
      timeoutRemaining,
      transactionId: 0,
      previousAsync,
      previousBreakpoints,
      previousTimePoint,
      committed: false,
    };
    this.#pendingRestore = pending;
    this.beginRestoreWait();
    try {
      const response = await this.request({ type: "restorePrepare", data: snapshot.runtime });
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "restorePrepared") {
        throw new Error(`unexpected response ${response.type}`);
      }
      if (lifecycleEpoch !== this.#lifecycleEpoch || this.#disposed) {
        await this.request({
          type: "restoreAbort",
          transactionId: response.transactionId,
        }).catch(() => undefined);
        throw new Error("runtime changed while restore was pending");
      }
      const state: RuntimeRestoreTransactionState = {
        snapshot,
        lifecycleEpoch,
        inputEpoch,
        previousState,
        timeoutRemaining,
        transactionId: response.transactionId,
        previousAsync,
        previousBreakpoints,
        previousTimePoint,
        committed: false,
      };
      pending.transactionId = response.transactionId;
      return state;
    } catch (error) {
      if (this.#pendingRestore === pending) this.#pendingRestore = null;
      this.finishRestoreWait();
      if (
        this.#lifecycleEpoch === lifecycleEpoch &&
        this.#faultEpoch !== lifecycleEpoch &&
        !this.#disposed
      ) {
        this.#state = previousState;
        this.resumeInputTimer(timeoutRemaining);
      }
      throw error;
    }
  }

  private async commitRestore(transactionId: bigint | number): Promise<void> {
    const state = this.#pendingRestore;
    if (!state) throw new Error("restore transaction is not prepared");
    if (state.transactionId !== transactionId) throw new Error("restore transaction id does not match");
    if (state.committed) throw new Error("restore transaction is already committed");
    if (state.lifecycleEpoch !== this.#lifecycleEpoch || this.#disposed || this.#state === "exiting") {
      throw new Error("runtime changed while restore was pending");
    }
    const response = await this.request({ type: "restoreCommit", transactionId: state.transactionId });
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "restoreCommitted") {
      throw new Error(`unexpected response ${response.type}`);
    }
    if (!this.ownsRestoreState(state)) {
      throw new Error("runtime changed while restore was pending");
    }
    state.committed = true;
  }

  private async finalizeRestore(transactionId: bigint | number): Promise<RuntimeRestorePublication> {
    const state = this.#pendingRestore;
    if (!state || !state.committed) throw new Error("restore transaction is not committed");
    if (state.transactionId !== transactionId) throw new Error("restore transaction id does not match");
    if (state.lifecycleEpoch !== this.#lifecycleEpoch || this.#disposed || this.#state === "exiting") {
      throw new Error("runtime changed while restore was pending");
    }
    let rustFinalized = false;
    try {
      this.restoreAsyncTaskHistory(state.snapshot.async);
      if (state.snapshot.timePoint !== null) this.#hostBridge.restoreTimePoint(state.snapshot.timePoint);
      if (this.#debugBreakpoints.length) {
        await this.configureDebugger(this.#debugBreakpoints, state.transactionId);
        if (state.lifecycleEpoch !== this.#lifecycleEpoch || this.#disposed) {
          throw new Error("runtime changed while restore was pending");
        }
      }
      const response = await this.request({ type: "restoreFinalize", transactionId: state.transactionId });
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "restored") {
        throw new Error(`unexpected response ${response.type}`);
      }
      rustFinalized = true;
      if (this.#pendingRestore === state) {
        this.#pendingRestore = null;
        this.finishRestoreWait();
      }
      return {
        event: response.event,
        epoch: state.lifecycleEpoch,
        inputTimeoutRemaining: state.snapshot.inputTimeoutRemaining,
      };
    } catch (error) {
      if (!rustFinalized && this.ownsRestoreState(state)) {
        this.restoreAsyncTaskHistory(state.previousAsync.snapshot);
        this.#hostBridge.restoreTimePoint(state.previousTimePoint);
        await this.abortRestore(transactionId).catch(() => undefined);
      }
      throw error;
    }
  }

  private isRestorePublicationCurrent(publication: RuntimeRestorePublication): boolean {
    return publication.epoch === this.#lifecycleEpoch &&
      !this.#disposed && this.#pendingRestore === null &&
      this.#faultEpoch !== publication.epoch && this.#state !== "exiting";
  }

  private async publishRestore(publication: RuntimeRestorePublication): Promise<void> {
    if (!this.isRestorePublicationCurrent(publication)) return;
    await this.restoreEvent(
      publication.event,
      publication.epoch,
      publication.inputTimeoutRemaining,
      false,
    );
  }

  private async abortRestore(transactionId: bigint | number): Promise<void> {
    const state = this.#pendingRestore;
    if (!state) return;
    if (state.transactionId !== transactionId) throw new Error("restore transaction id does not match");
    const response = await this.request({ type: "restoreAbort", transactionId });
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "restoreAborted") {
      throw new Error(`unexpected response ${response.type}`);
    }
    const ownsState = this.ownsRestoreState(state);
    if (this.#pendingRestore === state) {
      this.#pendingRestore = null;
      this.finishRestoreWait();
    }
    if (ownsState) {
      this.#state = state.previousState;
      if (this.#inputEpoch === state.inputEpoch) this.resumeInputTimer(state.timeoutRemaining);
    }
  }

  private ownsRestoreState(state: RuntimeRestoreTransactionState): boolean {
    return (
      this.#pendingRestore === state &&
      state.lifecycleEpoch === this.#lifecycleEpoch &&
      this.#state !== "exiting" &&
      !this.#disposed
    );
  }

  private async restoreEvent(
    event: VmEvent | null,
    epoch: number,
    inputTimeoutRemaining: number | null,
    configure = true,
  ): Promise<void> {
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    this.clearInputWait();
    this.#state = "ready";
    this.invalidateHostVariables(true);
    await this.initializeHostVariables();
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    if (configure && this.#debugBreakpoints.length) {
      await this.configureDebugger(this.#debugBreakpoints);
      if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    }
    if (epoch !== this.#lifecycleEpoch || this.#disposed) return;
    if (event) this.handleEvent(
      inputTimeoutRemaining !== null && event.type === "needInput" && event.timeoutMs !== null
        ? { ...event, timeoutMs: Math.ceil(Math.min(inputTimeoutRemaining, event.timeoutMs)) }
        : event,
    );
  }
}

interface RuntimeInternal {
  drainHostMutations(): Promise<void>;
  transport: WorkerTransport;
  request(request: RuntimeRequest): Promise<RuntimeResponse>;
  restore(data: Uint8Array): Promise<void>;
  restoreReplayAsync(snapshot: RuntimeSnapshotAsync): void;
  replaySharedMemoryNextHandle(): number;
  restoreReplaySharedMemoryNextHandle(handle: number): void;
  prepareReplayRollback(data: Uint8Array, isCurrent: () => boolean): () => Promise<void>;
  prepareRestore(data: Uint8Array): Promise<RuntimeRestoreTransactionState>;
  commitRestore(transactionId: bigint | number): Promise<void>;
  finalizeRestore(transactionId: bigint | number): Promise<RuntimeRestorePublication>;
  isRestorePublicationCurrent(publication: RuntimeRestorePublication): boolean;
  publishRestore(publication: RuntimeRestorePublication): Promise<void>;
  failRestorePublication(error: unknown, epoch: number): void;
  abortRestore(transactionId: bigint | number): Promise<void>;
  encodeSnapshot(runtime: Uint8Array): Uint8Array;
  state(): RuntimeState;
  consoleDisplay(): ConsoleDisplay;
  inputCountdown(): number | null;
  inputTimeoutRemaining(): number | null;
  inputTimerHeld(): boolean;
  syncHostVariables(): Promise<void>;
  invalidateHostVariables(): void;
  hostLineString(): string | undefined;
  overrideHostLine(lineString: string | null | undefined): void;
  submitMouseInput(
    value: string,
    mouse: MouseInputSubmission,
    beforeSubmit?: BeforeInputSubmission,
  ): Promise<boolean>;
  submitPrimitiveInput(input: PrimitiveInput, beforeSubmit?: BeforeInputSubmission): Promise<boolean>;
  submitHotkeyInput(
    keyData: number,
    beforeSubmit?: BeforeInputSubmission,
  ): Promise<boolean>;
  clearMacroMessageSkip(): Promise<void>;
  hotkeyAvailable(): boolean;
  reload(bundle: ProgramBundle, onCommitted?: () => void): Promise<readonly CompileDiagnostic[]>;
  beginReload(): Promise<number>;
  finalizeReload(id: number): Promise<void>;
  abortReload(id: number): Promise<void>;
  evaluate(expression: string): Promise<RuntimeValue>;
  mutateVariables(changes: readonly (readonly [string, RuntimeValue])[]): Promise<void>;
  configureDebugger(
    breakpoints: readonly DebugBreakpoint[],
  ): Promise<readonly DebugBreakpointResolution[]>;
  debugBreakpoints(): readonly DebugBreakpoint[];
  debugCommand(command: DebugCommand): Promise<void>;
  startAsyncTask(
    functionName: string,
    arguments_: readonly RuntimeValue[],
  ): Promise<AsyncTaskHandle>;
  assertSnapshotable(): void;
  snapshotToken(): number;
  assertSnapshotCurrent(token: number): void;
  cancelAsyncTasks(): void;
  cancelHostMutations(): void;
  clearSharedMemory(): Promise<void>;
  prepareQuickSnapshot(): () => void;
  holdInputTimer(): () => void;
  pauseForSelection(): RuntimeSelectionPause;
  failReloadRollback(error: unknown): void;
}

const runtimeInternals = new WeakMap<RuntimeController, RuntimeInternal>();

export function createRuntimeController(
  options: RuntimeOptions = {},
): RuntimeController {
  const session = new RuntimeSession(options);
  let controller: RuntimeController;
  controller = Object.freeze<RuntimeController>({
    load: (bundle: ProgramBundle) => session.load(bundle),
    start: () => session.start(),
    submitInput: (value: string, echo?: boolean, options?: InputSubmissionOptions) =>
      session.submitInput(value, echo, options),
    inspect: (targets, page) => session.inspect(targets, page),
    stop: () => session.stop(),
    dispose: () => {
      runtimeInternals.delete(controller);
      return session.dispose();
    },
  });
  const internal = runtimeInternals.get(session);
  if (!internal) throw new Error("runtime session initialization failed");
  runtimeInternals.set(controller, internal);
  return controller;
}

export function runtimeState(runtime: RuntimeController): RuntimeState {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.state();
}

export function runtimeInputCountdown(runtime: RuntimeController): number | null {
  return runtimeInternals.get(runtime)?.inputCountdown() ?? null;
}

export function runtimeInputTimeoutRemaining(runtime: RuntimeController): number | null {
  return runtimeInternals.get(runtime)?.inputTimeoutRemaining() ?? null;
}

export function runtimeInputTimerHeld(runtime: RuntimeController): boolean {
  return runtimeInternals.get(runtime)?.inputTimerHeld() ?? false;
}

export function holdRuntimeInputTimer(runtime: RuntimeController): () => void {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.holdInputTimer();
}

export function runtimeConsoleDisplay(runtime: RuntimeController): ConsoleDisplay {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return { ...internal.consoleDisplay() };
}

export function clearRuntimeMacroMessageSkip(runtime: RuntimeController): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.clearMacroMessageSkip();
}

export function syncRuntimeHostVariables(runtime: RuntimeController): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.syncHostVariables();
}

export function invalidateRuntimeHostVariables(runtime: RuntimeController): void {
  runtimeInternals.get(runtime)?.invalidateHostVariables();
}

export function runtimeHostLineString(runtime: RuntimeController): string | undefined {
  return runtimeInternals.get(runtime)?.hostLineString();
}

export function overrideRuntimeHostLine(runtime: RuntimeController, lineString: string | null | undefined): void {
  runtimeInternals.get(runtime)?.overrideHostLine(lineString);
}

export async function beginRuntimeReload(runtime: RuntimeController): Promise<RuntimeReloadTransaction> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return { runtime, id: await internal.beginReload() };
}

export async function finalizeRuntimeReload(transaction: RuntimeReloadTransaction): Promise<void> {
  const internal = runtimeInternals.get(transaction.runtime);
  if (!internal) throw new Error("runtime is disposed");
  await internal.finalizeReload(transaction.id);
}

export async function abortRuntimeReload(transaction: RuntimeReloadTransaction): Promise<void> {
  await runtimeInternals.get(transaction.runtime)?.abortReload(transaction.id);
}

export function hotReloadRuntime(
  runtime: RuntimeController,
  bundle: ProgramBundle,
  onCommitted?: () => void,
): Promise<readonly CompileDiagnostic[]> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.reload(bundle, onCommitted);
}

export function evaluateRuntimeExpression(
  runtime: RuntimeController,
  expression: string,
): Promise<RuntimeValue> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.evaluate(expression);
}

export function mutateRuntimeVariables(
  runtime: RuntimeController,
  changes: readonly (readonly [string, RuntimeValue])[],
): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.mutateVariables(changes);
}

export function configureRuntimeDebugger(
  runtime: RuntimeController,
  breakpoints: readonly DebugBreakpoint[],
): Promise<readonly DebugBreakpointResolution[]> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.configureDebugger(breakpoints);
}

export function commandRuntimeDebugger(
  runtime: RuntimeController,
  command: DebugCommand,
): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.debugCommand(command);
}

export function runtimeDebuggerBreakpoints(
  runtime: RuntimeController,
): readonly DebugBreakpoint[] {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return cloneDebugBreakpoints(internal.debugBreakpoints());
}

export function startAsyncRuntimeTask(
  runtime: RuntimeController,
  functionName: string,
  arguments_: readonly RuntimeValue[] = [],
): Promise<AsyncTaskHandle> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.startAsyncTask(functionName, arguments_);
}

export function submitPrimitiveInput(
  runtime: RuntimeController,
  input: PrimitiveInput,
  beforeSubmit?: BeforeInputSubmission,
): Promise<boolean> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.submitPrimitiveInput(input, beforeSubmit);
}

export function hotkeyAvailable(runtime: RuntimeController): boolean {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.hotkeyAvailable();
}

export function submitHotkeyInput(
  runtime: RuntimeController,
  keyData: number,
  beforeSubmit?: BeforeInputSubmission,
): Promise<boolean> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.submitHotkeyInput(keyData, beforeSubmit);
}

export function submitMouseInput(
  runtime: RuntimeController,
  value: string,
  mouse: MouseInputSubmission,
  beforeSubmit?: BeforeInputSubmission,
): Promise<boolean> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.submitMouseInput(value, mouse, beforeSubmit);
}

export function cancelRuntimeHostMutations(runtime: RuntimeController): void {
  const internal = runtimeInternals.get(runtime);
  if (!internal) return;
  internal.cancelHostMutations();
}

export function drainRuntimeHostMutations(runtime: RuntimeController): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.drainHostMutations();
}

export function pauseRuntimeForSelection(runtime: RuntimeController): RuntimeSelectionPause {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.pauseForSelection();
}

export function failRuntimeReloadRollback(runtime: RuntimeController, error: unknown): void {
  runtimeInternals.get(runtime)?.failReloadRollback(error);
}

export async function snapshotRuntime(
  runtime: RuntimeController,
  signal?: AbortSignal,
): Promise<Uint8Array> {
  signal?.throwIfAborted();
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  const release = internal.holdInputTimer();
  try {
    const token = internal.snapshotToken();
    const response = await abortableHostWait(internal.request({ type: "snapshot" }), signal);
    internal.assertSnapshotCurrent(token);
    if (response.type === "error") throw new Error(response.message);
    if (response.type !== "bytes") throw new Error(`unexpected response ${response.type}`);
    return internal.encodeSnapshot(response.data);
  } finally {
    release();
  }
}

export async function snapshotRuntimeForQuickSave(
  runtime: RuntimeController,
): Promise<Uint8Array> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  const resumeInputTimer = internal.prepareQuickSnapshot();
  try {
    return await snapshotRuntime(runtime);
  } finally {
    resumeInputTimer();
  }
}

export async function restoreRuntime(
  runtime: RuntimeController,
  data: Uint8Array,
): Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  await internal.restore(data);
}

export function restoreRuntimeReplayAsync(runtime: RuntimeController, snapshot: RuntimeSnapshotAsync): void {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  internal.restoreReplayAsync(snapshot);
}

export function runtimeReplaySharedMemoryNextHandle(runtime: RuntimeController): number {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.replaySharedMemoryNextHandle();
}

export function restoreRuntimeReplaySharedMemoryNextHandle(runtime: RuntimeController, handle: number): void {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  internal.restoreReplaySharedMemoryNextHandle(handle);
}

export function prepareRuntimeReplayRollback(
  runtime: RuntimeController,
  snapshot: Uint8Array,
  isCurrent: () => boolean,
): () => Promise<void> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  return internal.prepareReplayRollback(snapshot, isCurrent);
}

export async function prepareRuntimeRestore(
  runtime: RuntimeController,
  data: Uint8Array,
): Promise<RuntimeRestoreTransaction> {
  const internal = runtimeInternals.get(runtime);
  if (!internal) throw new Error("runtime is disposed");
  const state = await internal.prepareRestore(data);
  return {
    runtime,
    snapshot: state.snapshot,
    lifecycleEpoch: state.lifecycleEpoch,
    inputEpoch: state.inputEpoch,
    previousState: state.previousState,
    timeoutRemaining: state.timeoutRemaining,
    transactionId: state.transactionId,
    phase: "prepared",
  };
}

function assertRestoreTransaction(
  transaction: RuntimeRestoreTransaction,
  phase: RuntimeRestoreTransactionPhase,
): RuntimeInternal {
  const internal = runtimeInternals.get(transaction.runtime);
  if (!internal) throw new Error("runtime is disposed");
  if (transaction.phase !== phase) {
    throw new Error(`restore transaction is ${transaction.phase}, expected ${phase}`);
  }
  return internal;
}

export async function commitRuntimeRestore(
  transaction: RuntimeRestoreTransaction,
): Promise<void> {
  const internal = assertRestoreTransaction(transaction, "prepared");
  await internal.commitRestore(transaction.transactionId);
  transaction.phase = "committed";
}

export async function finalizeRuntimeRestore(
  transaction: RuntimeRestoreTransaction,
  beforePublish?: (event: VmEvent | null) => void,
): Promise<void> {
  const internal = assertRestoreTransaction(transaction, "committed");
  const publication = await internal.finalizeRestore(transaction.transactionId);
  transaction.phase = "finalized";
  if (!internal.isRestorePublicationCurrent(publication)) return;
  try {
    beforePublish?.(publication.event);
    await internal.publishRestore(publication);
  } catch (error) {
    internal.failRestorePublication(error, publication.epoch);
    throw error;
  }
}

export async function abortRuntimeRestore(
  transaction: RuntimeRestoreTransaction,
): Promise<void> {
  if (transaction.phase === "finalized" || transaction.phase === "aborted") return;
  const internal = runtimeInternals.get(transaction.runtime);
  if (!internal) {
    transaction.phase = "aborted";
    return;
  }
  await internal.abortRestore(transaction.transactionId);
  transaction.phase = "aborted";
}
