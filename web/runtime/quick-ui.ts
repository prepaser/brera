import {
  encodeQuickContinuation,
  decodeQuickContinuationView,
  MAX_QUICK_SAVE_BYTES,
  type QuickMemoryOverlay,
  type QuickPrompt,
} from "./continuation.js";
import {
  abortRuntimeRestore,
  commitRuntimeRestore,
  finalizeRuntimeRestore,
  pauseRuntimeForSelection,
  prepareRuntimeRestore,
  type RuntimeRestoreTransaction,
  type RuntimeController,
} from "./controller.js";
import { abortableHostWait } from "./runtime-helpers.js";
import {
  type QuickStorage,
  type QuickSaveMode,
} from "./quick-store.js";
import type { MemoryWriteOverlay } from "./project.js";
import { isOwnedMemoryOverlayFile, prepareMemoryWriteOverlayReplacement } from "./project-memory-overlay.js";
import { validateConsoleSnapshot, type ConsoleSnapshot } from "./console-model.js";
import type { VmEvent } from "./protocol.js";

interface QuickElements {
  readonly input: HTMLInputElement | null;
  readonly quickSave: HTMLButtonElement | null;
  readonly quickLoad: HTMLButtonElement | null;
  readonly quickMode: HTMLSelectElement | null;
  readonly memoryOnly: HTMLInputElement | null;
}

interface QuickUiOptions {
  readonly elements: QuickElements;
  readonly getSession: () => QuickUiSession | null;
  readonly isCurrentSession: (session: QuickUiSession) => boolean;
  readonly isRuntimeOwner: (runtime: RuntimeController, epoch: number) => boolean;
  readonly isSelectionBlocked: () => boolean;
  readonly isLoading: () => boolean;
  readonly coordinateSourceOperation: <T>(runtime: RuntimeController, operation: () => Promise<T>) => Promise<T>;
  readonly snapshotRuntimeForQuickSave: (runtime: RuntimeController) => Promise<Uint8Array>;
  readonly runtimeState: (runtime: RuntimeController) => string;
  readonly getConsoleSnapshot: () => ConsoleSnapshot;
  readonly getPrompt: () => QuickPrompt;
  readonly prepareConsoleRestore: (snapshot: ConsoleSnapshot, prompt?: QuickPrompt) => () => void;
  readonly rebindConsoleChoices: (event: Extract<VmEvent, { type: "needInput" }>) => void;
  readonly renderConsole: () => void;
  readonly setStatus: (value: string) => void;
  readonly setNotice: (value: string) => void;
  readonly clearInputPresentation: () => void;
  readonly updateInputAvailability: () => void;
  readonly canFocusInput: () => boolean;
  readonly invalidateReplay: (status: string) => void;
  readonly invalidateImages: () => void;
  readonly ensureRollingReplay: (runtime: RuntimeController, epoch: number) => Promise<void>;
}

export interface QuickUiSession {
  readonly runtime: RuntimeController;
  readonly store: QuickStorage;
  readonly memoryOverlay: MemoryWriteOverlay | null;
  readonly extensionScoped: boolean;
  readonly quickScope: string;
  readonly launchEpoch: number;
  readonly runtimeEpoch: number;
  readonly replayFingerprint: string;
}

export interface QuickUi {
  busy(): boolean;
  invalidateBusy(): void;
  save(): Promise<void>;
  load(): Promise<void>;
  exportFile(): Promise<Uint8Array | null>;
  loadFile(file: Blob): Promise<void>;
  updateButtons(): void;
}

export function createQuickUi(options: QuickUiOptions): QuickUi {
  let quickBusy = false;
  let quickBusyToken = 0;
  let quickAbortController: AbortController | null = null;
  let restoreInputFocus = false;

  return {
    busy: () => quickBusy,
    invalidateBusy,
    save: saveQuick,
    load: loadQuick,
    exportFile: exportQuickFile,
    loadFile: (file) => loadQuick(file),
    updateButtons,
  };

  function beginBusy(): number {
    const token = ++quickBusyToken;
    const { input, quickSave, quickLoad } = options.elements;
    const active = input?.ownerDocument.activeElement;
    restoreInputFocus = !!active && (active === input || active === quickSave || active === quickLoad);
    quickAbortController?.abort();
    quickAbortController = new AbortController();
    quickBusy = true;
    updateButtons();
    options.updateInputAvailability();
    return token;
  }

  function finishBusy(token: number, restoreFocus: boolean): void {
    if (quickBusyToken !== token) return;
    quickBusy = false;
    quickAbortController = null;
    updateButtons();
    options.updateInputAvailability();
    const input = options.elements.input;
    if (restoreFocus && restoreInputFocus && input && !input.disabled && options.canFocusInput() &&
      input.ownerDocument.activeElement === input.ownerDocument.body) {
      input.focus({ preventScroll: true });
    }
    restoreInputFocus = false;
  }

  function invalidateBusy(): void {
    ++quickBusyToken;
    restoreInputFocus = false;
    quickBusy = false;
    quickAbortController?.abort();
    quickAbortController = null;
    updateButtons();
    options.updateInputAvailability();
  }

  async function saveQuick(): Promise<void> {
    const session = options.getSession();
    if (
      !session ||
      quickBusy ||
      options.isSelectionBlocked() ||
      options.isLoading() ||
      options.runtimeState(session.runtime) === "faulted"
    )
      return;
    const busyToken = beginBusy();
    const signal = quickAbortController?.signal;
    const ownsRuntime = () =>
      options.isRuntimeOwner(session.runtime, session.runtimeEpoch);
    const current = () =>
      options.isCurrentSession(session) &&
      ownsRuntime() &&
      quickBusyToken === busyToken &&
      !options.isSelectionBlocked() &&
      !options.isLoading();
    const mode = quickSaveMode();
    const memory = options.elements.memoryOnly?.checked ?? false;
    try {
      await options.coordinateSourceOperation(session.runtime, async () => {
        if (!current()) return;
        const runtimeSnapshot = await options.snapshotRuntimeForQuickSave(session.runtime);
        if (!current()) return;
        const consoleSnapshot = options.getConsoleSnapshot();
        validateConsoleSnapshot(consoleSnapshot);
        const stableBuffers = new Set<ArrayBufferLike>();
        if (runtimeSnapshot.buffer instanceof ArrayBuffer) stableBuffers.add(runtimeSnapshot.buffer);
        const memoryOverlay = snapshotQuickMemoryOverlay(session.memoryOverlay, stableBuffers);
        const fileBytes = memoryOverlay.files.reduce((total, file) => total + file.data.byteLength, 0);
        if (fileBytes + runtimeSnapshot.byteLength >= MAX_QUICK_SAVE_BYTES) {
          throw new Error("quick save exceeds 64 MiB; memory-only files and runtime state share this limit");
        }
        const data = await encodeQuickContinuation(
          runtimeSnapshot,
          consoleSnapshot,
          session.quickScope,
          session.replayFingerprint,
          memoryOverlay,
          options.getPrompt(),
          signal,
          stableBuffers,
        );
        if (!current()) return;
        const location = await session.store.write(data, mode, memory, signal);
        if (current()) options.setNotice(`Quick saved (${location})`);
      });
    } catch (error) {
      if (current()) {
        options.setStatus(
          `Quick save failed: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
    } finally {
      finishBusy(busyToken, ownsRuntime());
    }
  }

  async function exportQuickFile(): Promise<Uint8Array | null> {
    const session = options.getSession();
    if (!session || quickBusy || options.isSelectionBlocked() || options.isLoading()) return null;
    const token = beginBusy();
    const signal = quickAbortController?.signal;
    const current = () => options.isCurrentSession(session) &&
      options.isRuntimeOwner(session.runtime, session.runtimeEpoch) &&
      quickBusyToken === token && !options.isSelectionBlocked() && !options.isLoading();
    try {
      return await options.coordinateSourceOperation(session.runtime, async () => {
        if (!current()) return null;
        const data = await session.store.read(quickSaveMode(), options.elements.memoryOnly?.checked ?? false, signal);
        if (!current()) return null;
        if (!data) options.setStatus("No quick save");
        return data;
      });
    } catch (error) {
      if (current()) options.setStatus(`Quick save export failed: ${describeQuickError(error)}`);
      return null;
    } finally {
      finishBusy(token, options.isRuntimeOwner(session.runtime, session.runtimeEpoch));
    }
  }

  async function loadQuick(file?: Blob): Promise<void> {
    const session = options.getSession();
    if (
      !session ||
      quickBusy ||
      options.isSelectionBlocked() ||
      options.isLoading()
    )
      return;
    const busyToken = beginBusy();
    const signal = quickAbortController?.signal;
    const ownsRuntime = () =>
      options.isRuntimeOwner(session.runtime, session.runtimeEpoch);
    const current = () =>
      options.isCurrentSession(session) &&
      ownsRuntime() &&
      quickBusyToken === busyToken &&
      !options.isSelectionBlocked() &&
      !options.isLoading();
    const mode = quickSaveMode();
    const memory = options.elements.memoryOnly?.checked ?? false;
    let loaded = false;
    let finalized = false;
    let pause: ReturnType<typeof pauseRuntimeForSelection> | null = null;
    try {
      pause = pauseRuntimeForSelection(session.runtime);
      const boundary = await abortableHostWait(pause.readyOrHost, signal);
      if (boundary === "waitingHost") throw new Error("Quick Load is unavailable while a host request is pending");
      await options.coordinateSourceOperation(session.runtime, async () => {
        if (!current()) return;
        if (file && file.size > MAX_QUICK_SAVE_BYTES) throw new Error("quick save exceeds 64 MiB");
        const data = file
          ? new Uint8Array(await abortableHostWait(file.arrayBuffer(), signal))
          : await session.store.read(mode, memory, signal);
        if (!current()) return;
        if (!data) {
          options.setStatus("No quick save");
          return;
        }
        if (data.byteLength > MAX_QUICK_SAVE_BYTES) throw new Error("quick save exceeds 64 MiB");
        const continuation = decodeQuickContinuationView(data);
        if (continuation.scope !== session.quickScope) {
          throw new Error("quick save belongs to a different project or extension. Select the original project and extensions.");
        }
        const publishConsole = options.prepareConsoleRestore(continuation.console, continuation.prompt);
        const nextMemoryOverlay = continuation.memoryOverlay;
        const memoryOverlay = session.memoryOverlay;
        let transaction: RuntimeRestoreTransaction | null = null;
        let overlayReplacement: ReturnType<typeof prepareMemoryWriteOverlayReplacement> | undefined;
        try {
          transaction = await prepareRuntimeRestore(session.runtime, continuation.runtime);
          if (!current()) {
            await abortRuntimeRestore(transaction);
            return;
          }
          if (memoryOverlay && nextMemoryOverlay) {
            overlayReplacement = prepareMemoryWriteOverlayReplacement(
              memoryOverlay,
              new Map(nextMemoryOverlay.files.map(({ key, path, data }) => [key, { path, data }])),
              new Set(nextMemoryOverlay.deleted),
            );
          }
          await commitRuntimeRestore(transaction);
          if (!current()) {
            await abortRuntimeRestore(transaction);
            return;
          }
          try {
            await finalizeRuntimeRestore(transaction, (event) => {
              if (!ownsRuntime()) return;
              overlayReplacement?.commit();
              publishConsole();
              if (event?.type === "needInput") options.rebindConsoleChoices(event);
              options.renderConsole();
            });
          } finally {
            finalized = transaction.phase === "finalized";
            if (finalized && ownsRuntime()) {
              options.invalidateReplay("Replay recorder reset after quick load.");
            }
          }
          if (!ownsRuntime()) return;
          if (finalized) options.invalidateImages();
          if (finalized && options.runtimeState(session.runtime) === "ready") {
            await session.runtime.start();
          }
          if (!current()) return;
        } catch (error) {
          if (transaction && transaction.phase !== "finalized" && transaction.phase !== "aborted") {
            try {
              await abortRuntimeRestore(transaction);
            } catch (rollbackError) {
              throw new AggregateError(
                [error, rollbackError],
                "quick load failed and could not restore the active session",
              );
            }
          }
          if (!current()) return;
          throw error;
        } finally {
          overlayReplacement?.rollback();
        }
        loaded = true;
      });
    } catch (error) {
      if (current() && options.runtimeState(session.runtime) === "faulted") {
        options.clearInputPresentation();
      }
      if (current()) {
        options.setStatus(`Quick load failed: ${describeQuickError(error)}`);
      }
    } finally {
      try {
        await pause?.resume();
      } finally {
        finishBusy(busyToken, ownsRuntime());
      }
      if (finalized && ownsRuntime() && !quickBusy) options.renderConsole();
      if (loaded && options.isCurrentSession(session)) {
        options.setNotice("Quick loaded");
      }
      if (ownsRuntime() && (finalized || options.isCurrentSession(session))) {
        void options.ensureRollingReplay(session.runtime, session.runtimeEpoch).catch(() => undefined);
      }
    }
  }

  function updateButtons(): void {
    const session = options.getSession();
    const available = session !== null;
    setQuickButtons(
      available &&
        !quickBusy &&
        !options.isSelectionBlocked() &&
        !options.isLoading(),
      available,
    );
    if (session && options.runtimeState(session.runtime) === "faulted" && options.elements.quickSave) {
      options.elements.quickSave.disabled = true;
    }
  }

  function setQuickButtons(enabled: boolean, available = enabled): void {
    for (const button of [options.elements.quickSave, options.elements.quickLoad]) {
      if (!button) continue;
      button.hidden = !available;
      button.disabled = !enabled;
    }
  }

  function quickSaveMode(): QuickSaveMode {
    const value = options.elements.quickMode?.value;
    return value === "project" || value === "session" || value === "browser"
      ? value
      : "auto";
  }
}

function describeQuickError(error: unknown): string {
  if (error instanceof AggregateError) {
    return `${error.message}: ${error.errors.map(describeQuickError).join("; ")}`;
  }
  return error instanceof Error ? error.message : String(error);
}

function snapshotQuickMemoryOverlay(
  overlay: MemoryWriteOverlay | null,
  stableBuffers: Set<ArrayBufferLike>,
): QuickMemoryOverlay {
  if (!overlay) return { files: [], deleted: [] };
  const unstableBuffers = new Set<ArrayBufferLike>();
  for (const file of overlay.files.values()) {
    if (isOwnedMemoryOverlayFile(file) && file.data.buffer instanceof ArrayBuffer) stableBuffers.add(file.data.buffer);
    else unstableBuffers.add(file.data.buffer);
  }
  for (const buffer of unstableBuffers) stableBuffers.delete(buffer);
  return {
    files: [...overlay.files]
      .map(([key, file]) => ({ key, path: file.path, data: file.data }))
      .sort(({ key: left }, { key: right }) => left.localeCompare(right)),
    deleted: [...overlay.deleted].sort(),
  };
}
