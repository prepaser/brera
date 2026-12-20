import {
  cancelRuntimeHostMutations,
  clearRuntimeMacroMessageSkip,
  overrideRuntimeHostLine,
  restoreRuntimeReplayAsync,
  restoreRuntimeReplaySharedMemoryNextHandle,
  runtimeState,
  snapshotRuntime,
  syncRuntimeHostVariables,
  type RuntimeController,
} from "./controller.js";
import { encodePacket, type HostRequest, type VmEvent } from "./protocol.js";
import {
  createCancellableWaiter,
  digest,
  isNondeterministicHost,
  ReplayCancellationError,
  replayOutcome,
  replayOutcomesEqual,
  ReplayTrace,
  runtimeReplayDigest,
  type CancellableWaiter,
  type ReplayDocument,
  type ReplayInput,
  type ReplayStep,
} from "./replay.js";
import { abortableHostWait as abortable } from "./runtime-helpers.js";
import { decodeRuntimeSnapshot } from "./runtime-snapshot.js";

const IDLE_WAIT_MS = 30_000;
const HOST_WAIT_MS = 5 * 60_000;
const MAX_STEP_MS = 30 * 60_000;

type ReplayResult = Extract<VmEvent, { type: "needInput" | "debugPause" | "halt" | "fault" }>;
type Phase = "preparing" | "capturing" | "exporting" | "importing";

interface Operation {
  readonly owner: RuntimeController;
  phase: Phase;
  readonly controller: AbortController;
  playback: Playback | null;
}

export class ReplaySession {
  #operation: Operation | null = null;

  constructor(
    private readonly memoryOnly: HTMLInputElement | null,
    private readonly changed: () => void,
  ) {}

  get busy(): boolean {
    return this.#operation !== null;
  }

  get blocksInput(): boolean {
    return this.playing || this.#operation?.phase === "capturing" || this.#operation?.phase === "exporting";
  }

  get importing(): boolean {
    return this.#operation?.phase === "importing";
  }

  get playing(): boolean {
    return this.playback !== null;
  }

  get playback(): Playback | null {
    return this.#operation?.playback ?? null;
  }

  begin(owner: RuntimeController, phase: Exclude<Phase, "capturing">): AbortController {
    if (this.busy) throw new Error("a replay is already running");
    const controller = new AbortController();
    this.#operation = { owner, phase, controller, playback: null };
    this.changed();
    return controller;
  }

  owns(signal: AbortSignal): boolean {
    return this.#operation?.controller.signal === signal;
  }

  capture(signal: AbortSignal): void {
    signal.throwIfAborted();
    const current = this.#operation;
    if (current?.controller.signal !== signal || current.phase !== "preparing") throw new ReplayCancellationError();
    current.phase = "capturing";
    this.changed();
  }

  startPlayback(signal: AbortSignal, document: ReplayDocument): Playback {
    signal.throwIfAborted();
    const current = this.#operation;
    if (current?.controller.signal !== signal || current.phase !== "importing") throw new ReplayCancellationError();
    const playback = new Playback(current.owner, signal, document, this.memoryOnly);
    current.playback = playback;
    this.changed();
    return playback;
  }

  endPlayback(playback: Playback): void {
    if (this.#operation?.playback !== playback) return;
    this.#operation.playback = null;
    playback.close();
    this.changed();
  }

  finish(signal: AbortSignal): boolean {
    if (!this.owns(signal)) return false;
    this.#operation = null;
    this.changed();
    return true;
  }

  cancelStart(owner: RuntimeController): void {
    const op = this.#operation;
    if (op?.owner === owner && (op.phase === "preparing" || op.phase === "capturing")) {
      op.controller.abort(new ReplayCancellationError("Replay recording cancelled"));
    }
  }

  cancelExport(owner: RuntimeController): boolean {
    const op = this.#operation;
    if (op?.owner !== owner || op.phase !== "exporting") return false;
    op.controller.abort(new ReplayCancellationError("Replay export cancelled"));
    return true;
  }

  cancelImport(owner: RuntimeController): void {
    if (this.#operation?.owner !== owner || !this.importing) return;
    // Playback retains ownership until rollback has restored the old session.
    if (this.playing) this.#operation.controller.abort(new ReplayCancellationError());
    else this.reset();
  }

  inputChanged(): void {
    if (this.#operation?.phase === "preparing" || (this.importing && !this.playing)) this.reset();
  }

  reset(): void {
    const op = this.#operation;
    if (!op) return;
    this.#operation = null;
    op.controller.abort(new ReplayCancellationError());
    if (op.playback) {
      op.playback.close();
      cancelRuntimeHostMutations(op.owner);
    }
    this.changed();
  }
}

interface PlaybackActions {
  input(): Extract<VmEvent, { type: "needInput" }> | null;
  consoleText(): string;
  resumeSetup(): Promise<void>;
  submit(input: ReplayInput): Promise<void>;
  assertCurrent(): void;
}

class Playback {
  #waiter: CancellableWaiter<ReplayResult> | null = null;
  #responses: ReplayStep["hostResponses"] = [];
  #ruleLengths: ReplayStep["ruleLengths"];
  #ruleIndex = 0;
  readonly #includeTimePoint: boolean;
  readonly #previousMemory: { checked: boolean; disabled: boolean } | null;
  #trace: ReplayTrace | null = null;

  get trace(): ReplayTrace | null {
    return this.#trace;
  }

  constructor(
    private readonly runtime: RuntimeController,
    readonly signal: AbortSignal,
    private readonly document: ReplayDocument,
    private readonly memoryOnly: HTMLInputElement | null,
  ) {
    this.#includeTimePoint = decodeRuntimeSnapshot(document.runtime).timePoint !== null;
    this.#previousMemory = memoryOnly && { checked: memoryOnly.checked, disabled: memoryOnly.disabled };
    if (memoryOnly) {
      memoryOnly.checked = true;
      memoryOnly.disabled = true;
    }
    signal.addEventListener("abort", this.#abortWait, { once: true });
  }

  readonly #abortWait = () => this.#waiter?.cancel();

  close(): void {
    this.signal.removeEventListener("abort", this.#abortWait);
    this.#waiter?.cancel();
    overrideRuntimeHostLine(this.runtime, undefined);
    if (this.memoryOnly && this.#previousMemory) {
      this.memoryOnly.checked = this.#previousMemory.checked;
      this.memoryOnly.disabled = this.#previousMemory.disabled;
    }
  }

  progress(event: VmEvent): void {
    if (event.type === "hostRequest") this.#waiter?.reset(HOST_WAIT_MS);
    else if (event.type === "yield" || event.type === "outputBatch") this.hostCompleted();
    else if (event.type === "quit") this.#waiter?.cancel(new Error("Replay stopped at game exit"));
  }

  hostCompleted(): void {
    this.#waiter?.reset(IDLE_WAIT_MS);
  }

  resolve(event: ReplayResult): void {
    this.#waiter?.resolve(event);
  }

  resolveHost(request: HostRequest) {
    if (request.kind === "textBox" && request.command === "get") {
      if (this.#responses[0]?.kind !== "textBox") return undefined;
    } else if (!isNondeterministicHost(request.kind)) return undefined;
    const expected = this.#responses.shift();
    if (!expected || expected.kind !== request.kind) throw new Error(`replay host request ${request.kind} differs`);
    return structuredClone(expected.response);
  }

  nextRuleLength(): number | undefined {
    return this.#ruleLengths?.[this.#ruleIndex++];
  }

  private waitForResult(timeoutMs: number): CancellableWaiter<ReplayResult> {
    if (this.#waiter) throw new Error("replay input waiter is already active");
    const waiter = createCancellableWaiter<ReplayResult>(
      timeoutMs,
      "replay timed out waiting for input",
      () => { this.#waiter = null; },
      Math.max(MAX_STEP_MS, timeoutMs + HOST_WAIT_MS),
    );
    this.#waiter = waiter;
    return waiter;
  }

  async run({ input, consoleText, resumeSetup, submit, assertCurrent }: PlaybackActions): Promise<void> {
    const activeRuntime = this.runtime;
    const signal = this.signal;
    const replayGenerations = new Map<string, string>();
    const recordedGenerations = new Map<string, string>();
    const matchesGeneration = (recorded: string, actual: string): boolean => {
      if (!recorded || !actual) return recorded === actual;
      const mappedActual = replayGenerations.get(recorded);
      const mappedRecorded = recordedGenerations.get(actual);
      if (mappedActual !== undefined || mappedRecorded !== undefined) {
        return mappedActual === actual && mappedRecorded === recorded;
      }
      replayGenerations.set(recorded, actual);
      recordedGenerations.set(actual, recorded);
      return true;
    };
    const verifyStep = async (
      step: ReplayStep,
      index: number,
      trace: ReplayTrace,
      event: ReplayResult,
    ): Promise<void> => {
      const outcome = replayOutcome(event);
      if (step.ruleLengths && this.#ruleIndex !== step.ruleLengths.length) {
        throw new Error(`replay diverged at step ${index + 1}: rule count differs`);
      }
      if (outcome.type === "needInput") {
        outcome.generation = recordedGenerations.get(outcome.generation) ?? outcome.generation;
      }
      const actual = {
        nextKind: event.type === "needInput" ? event.kind : "",
        outputDigest: trace.outputDigest(),
        consoleDigest: await digest(encodePacket(consoleText())),
        runtimeDigest: await runtimeReplayDigest(await abortable(snapshotRuntime(activeRuntime), signal), this.#includeTimePoint),
        hostDigest: trace.hostDigest(),
      };
      assertCurrent();
      for (const key of Object.keys(actual) as (keyof typeof actual)[]) {
        if (actual[key] !== step[key]) {
          throw new Error(`replay diverged at step ${index + 1}: ${key} differs`);
        }
      }
      if (!replayOutcomesEqual(outcome, step.outcome)) {
        throw new Error(`replay diverged at step ${index + 1}: outcome differs`);
      }
    };
    for (const [index, step] of this.document.steps.entries()) {
      assertCurrent();
      const inputEvent = input();
      if (
        !inputEvent ||
        !matchesGeneration(step.generation, String(inputEvent.generation)) ||
        inputEvent.kind !== step.kind
      ) {
        throw new Error(`replay diverged at step ${index + 1}: input generation or kind changed`);
      }
      const trace = new ReplayTrace();
      this.#trace = trace;
      this.#responses = structuredClone(step.hostResponses);
      this.#ruleLengths = step.ruleLengths;
      this.#ruleIndex = 0;
      overrideRuntimeHostLine(activeRuntime, step.input.hostLine ?? null);
      await abortable(syncRuntimeHostVariables(activeRuntime), signal);
      assertCurrent();
      if (step.input.type === "macroSkipClear") {
        await resumeSetup();
        assertCurrent();
        await abortable(clearRuntimeMacroMessageSkip(activeRuntime), signal);
        assertCurrent();
        const nextGeneration = String(inputEvent.generation);
        if (
          input() !== inputEvent ||
          runtimeState(activeRuntime) !== "waitingInput" ||
          !matchesGeneration(step.nextGeneration, nextGeneration) ||
          inputEvent.kind !== step.nextKind
        ) {
          throw new Error(`replay diverged at step ${index + 1}: macro control changed the input wait`);
        }
        await verifyStep(step, index, trace, inputEvent);
        continue;
      }
      const nextInput = this.waitForResult(
        step.input.type === "timeout"
          ? Math.max(IDLE_WAIT_MS, (inputEvent.timeoutMs ?? 0) + 1_000)
          : IDLE_WAIT_MS,
      );
      void nextInput.promise.catch(() => undefined);
      try {
        await resumeSetup();
        assertCurrent();
        await abortable(submit(step.input), signal);
      } catch (error) {
        nextInput.cancel();
        await nextInput.promise.catch(() => undefined);
        throw error;
      }
      const next = await nextInput.promise;
      assertCurrent();
      const actualNextGeneration = next.type === "needInput" ? String(next.generation) : "";
      if (!matchesGeneration(step.nextGeneration, actualNextGeneration)) {
        throw new Error(`replay diverged at step ${index + 1}: nextGeneration differs`);
      }
      if (
        next.type === "needInput" &&
        step.outcome.type === "needInput" &&
        !matchesGeneration(step.outcome.generation, actualNextGeneration)
      ) {
        throw new Error(`replay diverged at step ${index + 1}: outcome generation differs`);
      }
      if (step.asyncState) restoreRuntimeReplayAsync(activeRuntime, step.asyncState);
      if (step.sharedMemoryNextHandle !== null) restoreRuntimeReplaySharedMemoryNextHandle(activeRuntime, step.sharedMemoryNextHandle);
      await verifyStep(step, index, trace, next);
    }
    assertCurrent();
    await resumeSetup();
  }
}
