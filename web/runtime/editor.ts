import type {
  RuntimeController,
  RuntimeFrame,
  RuntimeInspection,
  RuntimeState,
  RuntimeSpan,
} from "./controller.js";
import { coordinateSessionOperation } from "./session-operations.js";
import {
  RuntimeCompileError,
  RuntimeEvaluationError,
  RuntimeReloadError,
  commandRuntimeDebugger,
  configureRuntimeDebugger,
  evaluateRuntimeExpression,
  mutateRuntimeVariables,
  runtimeState,
} from "./controller.js";
import { executeSourceOperation } from "./editor-source-operation.js";
import type {
  CompileDiagnostic,
  ProgramBundle,
  ProgramSource,
  RuntimeFault,
  RuntimeValue,
  VmEvent,
} from "./protocol.js";
import { EditorDebugState, EditorDraftState, type EditorBreakpoint, type EditorDraft } from "./editor-state.js";
import {
  applySourceEdits,
  indexSourceIdentities,
  remapSourceIdentityMap,
  sourceIndexByIdentity,
} from "./editor-source-identity.js";
import { isUnlocatedSpan } from "./runtime-types.js";
import { foldPath } from "./provider-paths.js";
import { EditorSourceSession } from "./editor-source-session.js";
import { LargeSourceEditor } from "./editor-large-source.js";
import { Text } from "@codemirror/state";
import { abortableHostWait } from "./runtime-helpers.js";
import { bundleSources, cloneBundle, cloneSources } from "./editor-source-helpers.js";
import type { EditorSourceTarget, EditorSourceWorkspace, SourceWriteReceipt } from "./editor-source-types.js";
export type {
  EditorSourceMetadata,
  EditorSourceReader,
  EditorSourceTarget,
  EditorSourceWorkspace,
} from "./editor-source-types.js";


interface EditorSources {
  memory: readonly ProgramSource[];
  raw: readonly ProgramSource[];
}

export interface EditorReplayActions {
  start(): Promise<void>;
  stopAndExport(): Promise<void | string>;
  importAndReplay(file: File): Promise<void>;
  cancelImport?(): void;
  cancelStart?(): void;
  cancelExport?(): void;
  exportRecent(): Promise<{ steps: number; bytes: number }>;
  exportDiagnostics(): Promise<void>;
  cancel(): void;
  invalidate?(): boolean | void;
  ready?(): boolean;
  sourceWritten?(receipt?: SourceWriteReceipt | null, signal?: AbortSignal): void | Promise<void>;
  sourceReloaded?(bundle: ProgramBundle): Promise<void>;
  sourceReloadBusy?(busy: boolean): void;
  sourceWriteUncertain?(message: string): void;
  busy?(): boolean;
  recording?(): boolean;
  beginDebuggerChange?(): () => void;
}

const VARIABLE_PAGE_SIZE = 100;

export class RuntimeEditor {
  readonly #root: Document;
  readonly #beforeOpen: (() => void) | undefined;
  readonly #layoutChanged: (() => void) | undefined;
  readonly #app: HTMLElement | null;
  readonly #open: HTMLButtonElement | null;
  readonly #close: HTMLButtonElement | null;
  readonly #panel: HTMLElement | null;
  readonly #status: HTMLElement | null;
  readonly #filter: HTMLInputElement | null;
  readonly #variables: HTMLElement | null;
  readonly #variablesApply: HTMLButtonElement | null;
  readonly #variablePager: HTMLElement | null;
  readonly #variableRange: HTMLElement | null;
  readonly #previousPage: HTMLButtonElement | null;
  readonly #nextPage: HTMLButtonElement | null;
  #variableOffset = 0;
  #variablesLoaded = false;
  #sourceIntentRevision = 0;
  readonly #sourceReloads = new Set<object>();
  #filterTimer: number | undefined;
  readonly #sourceSelect: HTMLSelectElement | null;
  readonly #rawSource: HTMLInputElement | null;
  readonly #source: HTMLTextAreaElement | null;
  readonly #lines: HTMLElement | null;
  readonly #sourceMeta: HTMLElement | null;
  readonly #sourceSave: HTMLButtonElement | null;
  readonly #replInput: HTMLInputElement | null;
  readonly #replRun: HTMLButtonElement | null;
  readonly #replOutput: HTMLElement | null;
  readonly #diagnosticsList: HTMLElement | null;
  readonly #debugStatus: HTMLElement | null;
  readonly #breakpointList: HTMLElement | null;
  readonly #watchInput: HTMLInputElement | null;
  readonly #watchList: HTMLElement | null;
  readonly #variableDiff: HTMLElement | null;
  readonly #replayRecord: HTMLButtonElement | null;
  readonly #replayExport: HTMLButtonElement | null;
  readonly #replayImport: HTMLButtonElement | null;
  readonly #replayFile: HTMLInputElement | null;
  readonly #replayStatus: HTMLElement | null;
  #runtime: RuntimeController | null = null;
  #bundle: ProgramBundle | null = null;
  #workspace: EditorSourceWorkspace | null = null;
  readonly #sourceSession = new EditorSourceSession();
  #sources: EditorSources = { memory: [], raw: [] };
  readonly #identityIndexes = new WeakMap<readonly ProgramSource[], ReturnType<typeof indexSourceIdentities>>();
  readonly #sourcePaths = new WeakMap<readonly ProgramSource[], readonly string[]>();
  readonly #pathIndexes = new WeakMap<readonly string[], SourcePathIndex>();
  #diagnostics: readonly CompileDiagnostic[] = [];
  #runtimeFault: RuntimeFault | null = null;
  #inspection: RuntimeInspection | null = null;
  #draftTargetValues = new Map<string, { target: string; value: RuntimeValue | null }>();
  #replay: EditorReplayActions | null = null;
  readonly #debugState = new EditorDebugState();
  #variableRows = new Map<string, { label: HTMLElement; field: HTMLInputElement | HTMLTextAreaElement; target: string; jsonString: boolean; type: RuntimeValue["type"]; baseline: string; composing: boolean }>();
  #breakpointRows: Array<{ breakpoint: EditorBreakpoint; enabled: HTMLInputElement; condition: HTMLInputElement; remove: HTMLButtonElement; label: HTMLSpanElement; status: HTMLSpanElement }> = [];
  readonly #breakpointDrafts = new Map<number, string>();
  readonly #appliedBreakpointConditions = new Map<number, { condition: string | null; enabled: boolean }>();
  #sourceReadController: AbortController | null = null;
  #attachmentEpoch = 0;
  #refreshEpoch = 0;
  readonly #draftState = new EditorDraftState();
  #renderedSourceBaseline: {
    epoch: number;
    key: string;
    text: string;
    sources: readonly ProgramSource[];
    workspace: EditorSourceWorkspace;
    reader: EditorSourceWorkspace["rawReader"] | null;
  } | null = null;
  #lineSource = "";
  #lineStarts = [0];
  #lineEdit: { text: string; start: number; end: number } | null = null;
  #gutterKey: string | null = null;
  #largeSource: LargeSourceEditor | null = null;
  #sourceOptionsKey: string | null = null;
  #replayImportBusy = false;
  #replayStartBusy = false;
  #replayStopBusy = false;
  #interactionBlocked = false;
  #debuggerRestorePending = false;
  #variableMutationPending = false;
  #editorResizeWindow: Window | null = null;
  #clampEditorWidth: (() => void) | null = null;
  #pauseVariables: ReadonlyMap<string, RuntimeValue> | null = null;
  #previousVariables: ReadonlyMap<string, RuntimeValue> | null = null;

  constructor(root: Document = document, beforeOpen?: () => void, layoutChanged?: () => void) {
    this.#root = root;
    this.#beforeOpen = beforeOpen;
    this.#layoutChanged = layoutChanged;
    this.#app = root.querySelector<HTMLElement>(".app");
    this.#open = root.querySelector<HTMLButtonElement>("#open-editor");
    this.#close = root.querySelector<HTMLButtonElement>("#close-editor");
    this.#panel = root.querySelector<HTMLElement>("#editor-panel");
    this.#status = root.querySelector<HTMLElement>("#editor-status");
    this.#filter = root.querySelector<HTMLInputElement>("#editor-var-filter");
    this.#variables = root.querySelector<HTMLElement>("#editor-var-list");
    this.#variablesApply = root.querySelector<HTMLButtonElement>("#editor-vars-apply");
    this.#variablePager = root.querySelector<HTMLElement>("#editor-vars-page");
    this.#variableRange = root.querySelector<HTMLElement>("#editor-vars-range");
    this.#previousPage = root.querySelector<HTMLButtonElement>("#editor-vars-prev");
    this.#nextPage = root.querySelector<HTMLButtonElement>("#editor-vars-next");
    this.#sourceSelect = root.querySelector<HTMLSelectElement>("#editor-stack-frame");
    this.#rawSource = root.querySelector<HTMLInputElement>("#editor-raw-source");
    this.#source = root.querySelector<HTMLTextAreaElement>("#editor-source");
    this.#lines = root.querySelector<HTMLElement>("#editor-source-lines");
    this.#sourceMeta = root.querySelector<HTMLElement>("#editor-scene-meta");
    this.#sourceSave = root.querySelector<HTMLButtonElement>("#editor-source-save");
    this.#replInput = root.querySelector<HTMLInputElement>("#editor-repl-input");
    this.#replRun = root.querySelector<HTMLButtonElement>("#editor-repl-run");
    this.#replOutput = root.querySelector<HTMLElement>("#editor-repl-output");

    this.#diagnosticsList = root.querySelector<HTMLElement>("#editor-diagnostics-list");
    this.#debugStatus = root.querySelector<HTMLElement>("#editor-debug-status");
    this.#breakpointList = root.querySelector<HTMLElement>("#editor-breakpoints");
    this.#watchInput = root.querySelector<HTMLInputElement>("#editor-watch-input");
    this.#watchList = root.querySelector<HTMLElement>("#editor-watches");
    this.#variableDiff = root.querySelector<HTMLElement>("#editor-variable-diff");
    this.#replayRecord = root.querySelector<HTMLButtonElement>("#editor-replay-record");
    this.#replayExport = root.querySelector<HTMLButtonElement>("#editor-replay-export");
    this.#replayImport = root.querySelector<HTMLButtonElement>("#editor-replay-import");
    this.#replayFile = root.querySelector<HTMLInputElement>("#editor-replay-file");
    this.#replayStatus = root.querySelector<HTMLElement>("#editor-replay-status");
    this.bind(root);
  }

  attach(
    runtime: RuntimeController,
    bundle: ProgramBundle,
    workspace: EditorSourceWorkspace,
    diagnostics: readonly CompileDiagnostic[],
    replay: EditorReplayActions,
  ): void {
    this.#draftState.abortSourceWrite();
    if (this.#replayImportBusy) this.#replay?.cancelImport?.();
    if (this.#replayStartBusy) this.#replay?.cancelStart?.();
    if (this.#replayStopBusy) this.#replay?.cancelExport?.();
    this.#replay?.cancel();
    this.#attachmentEpoch += 1;
    this.#sourceReloads.clear();
    this.#renderedSourceBaseline = null;
    this.#runtime = runtime;
    this.#bundle = cloneBundle(bundle);
    this.#workspace = workspace;
    this.#sourceSession.replace(workspace.rawReader ?? null);
    this.#sources = {
      memory: bundleSources(this.#bundle),
      raw: workspaceRawSources(workspace),
    };
    this.#diagnostics = [...diagnostics];
    this.#runtimeFault = null;
    this.#replay = replay;
    this.#inspection = null;
    this.#draftTargetValues.clear();
    this.#debugState.reset();
    this.#breakpointDrafts.clear();
    this.#appliedBreakpointConditions.clear();
    this.#pauseVariables = null;
    this.#previousVariables = null;
    this.#draftState.reset();
    this.#replayImportBusy = false;
    this.#replayStartBusy = false;
    this.#replayStopBusy = false;
    this.#interactionBlocked = false;
    this.#debuggerRestorePending = false;
    this.#variableMutationPending = false;
    this.clearRenderedState();
    if (this.#replayRecord) this.#replayRecord.disabled = false;
    if (this.#replayExport) this.#replayExport.disabled = true;
    if (this.#replayImport) this.#replayImport.disabled = false;
    if (this.#variablesApply) this.#variablesApply.disabled = true;
    if (this.#open) {
      this.#open.hidden = false;
      this.#open.disabled = false;
    }
    this.setStatus(`${this.#sources.memory.length} sources loaded`);
    if (this.#panel && !this.#panel.hidden) void this.refresh();
  }

  detach(): void {
    this.#draftState.abortSourceWrite();
    if (this.#replayImportBusy) this.#replay?.cancelImport?.();
    if (this.#replayStartBusy) this.#replay?.cancelStart?.();
    if (this.#replayStopBusy) this.#replay?.cancelExport?.();
    this.#replay?.cancel();
    this.#attachmentEpoch += 1;
    this.#sourceReloads.clear();
    this.#renderedSourceBaseline = null;
    this.#runtime = null;
    this.#bundle = null;
    this.#workspace = null;
    this.#sourceSession.replace(null);
    this.#sources = { memory: [], raw: [] };
    this.#diagnostics = [];
    this.#runtimeFault = null;
    this.#replay = null;
    this.#inspection = null;
    this.#draftTargetValues.clear();
    this.#debugState.reset();
    this.#breakpointDrafts.clear();
    this.#appliedBreakpointConditions.clear();
    this.#pauseVariables = null;
    this.#previousVariables = null;
    this.#draftState.reset();
    this.#replayImportBusy = false;
    this.#replayStartBusy = false;
    this.#replayStopBusy = false;
    this.#interactionBlocked = false;
    this.#debuggerRestorePending = false;
    this.#variableMutationPending = false;
    this.clearRenderedState();
    if (this.#replayRecord) this.#replayRecord.disabled = true;
    if (this.#replayExport) this.#replayExport.disabled = true;
    if (this.#replayImport) this.#replayImport.disabled = true;
    if (this.#variablesApply) this.#variablesApply.disabled = true;
    if (this.#open) {
      this.#open.hidden = true;
      this.#open.disabled = true;
    }
    this.close();
    this.setStatus("No game running.");
  }

  resetReplayControls(status?: string): void {
    if (this.#interactionBlocked) {
      if (this.#replayRecord) this.#replayRecord.disabled = true;
      if (this.#replayExport) this.#replayExport.disabled = true;
      if (this.#replayImport) this.#replayImport.disabled = true;
      if (status) this.setReplayStatus(status);
      return;
    }
    if (this.#replayImportBusy) return;
    if (this.#replayStartBusy) {
      if (this.#replayRecord) this.#replayRecord.disabled = true;
      if (this.#replayExport) this.#replayExport.disabled = true;
      if (this.#replayImport) this.#replayImport.disabled = true;
      if (status) this.setReplayStatus(status);
      return;
    }
    if (this.#replayStopBusy) {
      if (this.#replayRecord) this.#replayRecord.disabled = true;
      if (this.#replayExport) this.#replayExport.disabled = true;
      if (this.#replayImport) this.#replayImport.disabled = true;
      if (status) this.setReplayStatus(status);
      return;
    }
    if (this.#replay?.busy?.() === true) {
      if (this.#replayRecord) this.#replayRecord.disabled = true;
      if (this.#replayExport) this.#replayExport.disabled = true;
      if (this.#replayImport) this.#replayImport.disabled = true;
      if (status) this.setReplayStatus(status);
      return;
    }
    const replayReady = this.#replay?.ready?.() ?? true;
    const recording = this.#replay?.recording?.() === true;
    if (this.#replayRecord) this.#replayRecord.disabled = !this.#runtime || !this.#replay || !replayReady || recording;
    if (this.#replayExport) this.#replayExport.disabled = !this.#runtime || !this.#replay || !replayReady || !recording;
    if (this.#replayImport) this.#replayImport.disabled = !this.#runtime || !this.#replay || !replayReady || recording;
    if (status) this.setReplayStatus(status);
  }

  setInteractionBlocked(blocked: boolean): void {
    if (this.#interactionBlocked === blocked) return;
    this.#interactionBlocked = blocked;
    if (blocked) {
      this.#debugState.bumpWatchEpoch();
      this.#draftState.abortSourceWrite();
    }
    if (this.#open) this.#open.disabled = blocked || !this.#runtime;
    if (this.#sourceSelect) this.#sourceSelect.disabled = blocked || !this.#runtime;
    if (this.#rawSource) this.#rawSource.disabled = blocked || !this.#runtime;
    if (this.#replInput) this.#replInput.disabled = blocked || !this.#runtime;
    if (this.#replRun) this.#replRun.disabled = blocked || !this.#runtime;
    this.resetReplayControls();
    if (!blocked && !this.#variablesLoaded && this.tabVisible("vars")) void this.refresh();
    else this.renderVariables();
    this.requestSourceRender();
    this.renderDebugger();
    if (!blocked && this.#debuggerRestorePending) void this.restoreDebugger();
  }

  async open(): Promise<void> {
    if (this.#interactionBlocked || !this.#runtime || !this.#panel) return;
    this.#beforeOpen?.();
    this.#panel.hidden = false;
    this.#app?.classList.add("editor-open");
    this.#open?.classList.add("active");
    this.#clampEditorWidth?.();
    this.startEditorWidthTracking();
    this.#layoutChanged?.();

    await this.refresh();
    if (this.#panel.hidden === false && this.#close && !this.#panel.contains(this.#root.activeElement)) {
      this.#close.focus();
    }
  }

  activeBundle(): ProgramBundle {
    if (!this.#bundle) throw new Error("editor is not attached");
    return cloneBundle(this.#bundle);
  }

  private clearRuntimeFault(): void {
    if (!this.#runtimeFault) return;
    this.#runtimeFault = null;
    this.renderDiagnostics();
  }

  close(): void {
    this.#sourceReadController?.abort(new DOMException("Source read cancelled", "AbortError"));
    if (this.#replayImportBusy) this.#replay?.cancelImport?.();
    if (this.#replayStartBusy) this.#replay?.cancelStart?.();
    if (this.#replayStopBusy) this.#replay?.cancelExport?.();
    const restoreFocus = Boolean(
      this.#panel &&
        this.#root.activeElement !== null &&
        this.#panel.contains(this.#root.activeElement),
    );
    clearTimeout(this.#filterTimer);
    this.stopEditorWidthTracking();
    if (this.#panel) this.#panel.hidden = true;
    this.#app?.classList.remove("editor-open");
    this.#open?.classList.remove("active");
    this.#layoutChanged?.();
    if (restoreFocus && this.#open && !this.#open.hidden && !this.#open.disabled) {
      this.#open.focus();
    }
  }

  handleEvent(event: VmEvent): void {
    if ((event.type === "outputBatch" || event.type === "yield") && this.#variablesLoaded) {
      this.#variablesLoaded = false;
      ++this.#refreshEpoch;
      this.updateVariableApplyState();
    }
    if (event.type === "debugPause") {
      this.#runtimeFault = event.fault ?? null;
      this.renderDiagnostics();
      const runtime = this.#runtime;
      const epoch = this.#attachmentEpoch;
      this.#debugState.setPause(event);
      this.#previousVariables = this.#pauseVariables;
      this.#pauseVariables = null;
      void this.refresh().then(async () => {
        if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || this.#debugState.pause !== event)
          return;
        await this.evaluateWatches();
        if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || this.#debugState.pause !== event)
          return;
        if (!this.tabVisible("source")) this.#draftState.setSourceSelectionOverride(`source:${event.span.source}`);
        else if (this.#sourceSelect) this.#sourceSelect.value = `source:${event.span.source}`;
        this.requestSourceRender();
        this.renderDebugger();
      });
      return;
    }
    if (event.type !== "needInput" && event.type !== "halt" && event.type !== "fault") return;
    if (event.type === "fault") {
      this.#runtimeFault = event.fault;
      this.renderDiagnostics();
    } else {
      this.clearRuntimeFault();
    }
    this.#debugState.setPause(null);
    this.#variablesLoaded = false;
    ++this.#refreshEpoch;
    this.updateVariableApplyState();
    if (this.tabVisible("vars")) void this.refresh();
    queueMicrotask(() => {
      this.renderDebugger();
      this.updateVariableApplyState();
    });
  }

  async refresh(options: { render?: boolean } = {}): Promise<void> {
    const runtime = this.#runtime;
    if (this.#interactionBlocked || !runtime) return;
    clearTimeout(this.#filterTimer);
    const render = options.render !== false;
    const readVariables = render && this.tabVisible("vars");
    if (!readVariables) this.#variablesLoaded = false;
    const filters = readVariables ? this.variableFilters() : [];
    const offset = this.#variableOffset;
    const epoch = this.#attachmentEpoch;
    const refreshEpoch = ++this.#refreshEpoch;
    const current = () => epoch === this.#attachmentEpoch &&
      refreshEpoch === this.#refreshEpoch &&
      runtime === this.#runtime && !this.#interactionBlocked;
    this.setStatus("Inspecting runtime…");
    try {
      const drafts = [...this.#draftState.variableDrafts];
      const targets = [...new Set(drafts.map(([name, draft]) => draft.mutationTarget ?? name))];
      // Pause comparisons need both snapshots, including rows outside the visible page.
      const snapshot = this.#debugState.pause && (!this.#pauseVariables || this.#variableMutationPending);
      const page = { offset, limit: readVariables ? VARIABLE_PAGE_SIZE : 0, filters };
      let inspection = await runtime.inspect(targets, snapshot ? undefined : page);
      if (!current()) return;
      if (snapshot) {
        this.#pauseVariables = inspection.variables;
        if (filters.some(term => term.includes(":"))) {
          inspection = await runtime.inspect(targets, page);
          if (!current()) return;
        }
      }
      const targetValues = new Map<string, { target: string; value: RuntimeValue | null }>();
      const variables = drafts.length ? new Map(inspection.variables) : null;
      this.#variablesLoaded = readVariables;
      for (const [name, draft] of drafts) {
        const target = draft.mutationTarget ?? name;
        if (inspection.variables.has(name) && target === (inspection.mutationTargets?.get(name) ?? name)) continue;
        if (!inspection.targetValues?.has(target)) continue;
        const value = inspection.targetValues.get(target) ?? null;
        targetValues.set(name, { target, value });
        if (value !== null && !offset && !inspection.hasMoreVariables && !inspection.variables.has(name) &&
          (!filters.length || filters.some(filter => name.toUpperCase().includes(filter.toUpperCase())))) variables?.set(name, value);
      }
      this.#inspection = variables ? { ...inspection, variables } : inspection;
      this.#draftTargetValues = targetValues;
      if (render) {
        this.renderVariables();
        this.renderDiagnostics();
        this.renderSourceOptions();
        await this.renderSource();
        if (!current()) return;
        this.renderDebugger();
      }
      const warnings = this.#diagnostics.filter(({ severity }) => severity !== "error").length;
      const stats = this.#inspection.compileStats;
      if (this.#status) {
        this.#status.dataset.compileStats = stats
          ? [
              stats.sourceCount,
              String(stats.sourceBytes),
              stats.functionCount,
              stats.callableFunctions,
              stats.skippedFunctions,
              stats.instructionCount,
            ].join(",")
          : "";
        this.#status.dataset.skippedFunctions = String(this.#inspection.skippedFunctions.length);
        this.#status.dataset.executedFunctions = this.#inspection.execution.functions.join(",");
        this.#status.dataset.executedBuiltins = this.#inspection.execution.builtins.join(",");
        this.#status.dataset.specialCapabilities =
          this.#inspection.execution.specialCapabilities.join(",");
      }
      const variableCount = readVariables ? `${inspection.variables.size} variables${offset || inspection.hasMoreVariables ? " shown" : ""} · ` : "";
      this.setStatus(
        `${variableCount}${this.#inspection.frames.length} frames${stats ? ` · ${stats.callableFunctions}/${stats.functionCount} functions` : ""}${warnings ? ` · ${warnings} diagnostics` : ""}`,
      );
    } catch (error) {
      if (
        epoch === this.#attachmentEpoch &&
        refreshEpoch === this.#refreshEpoch &&
        runtime === this.#runtime
      ) {
        if (readVariables) this.#variablesLoaded = false;
        this.setStatus(error instanceof Error ? error.message : String(error));
      }
    }
  }

  private bind(root: Document): void {
    this.#open?.addEventListener("click", () => void this.open());
    this.#close?.addEventListener("click", () => {
      this.close();
    });
    root.addEventListener("keydown", (event) => {
      if (event.defaultPrevented || event.isComposing || event.key !== "Escape" || !this.#panel || this.#panel.hidden || !this.#panel.contains(root.activeElement)) return;
      event.preventDefault();
      event.stopPropagation();
      if (this.#largeSource?.closeSearch(event.target)) return;
      this.close();
    });
    root.querySelector<HTMLButtonElement>("#editor-vars-refresh")?.addEventListener("click", () => {
      void this.refresh();
    });
    this.#variablesApply?.addEventListener("click", () => void this.applyVariables());
    root.querySelector<HTMLButtonElement>("#editor-source-refresh")?.addEventListener("click", () => {
      void this.refresh();
    });
    root.querySelector<HTMLButtonElement>("#editor-diagnostics-refresh")?.addEventListener("click", () => {
      void this.refresh();
    });
    this.#replayRecord?.addEventListener("click", () => void this.startReplay());
    this.#replayExport?.addEventListener("click", () => void this.stopReplay());
    root.querySelector<HTMLButtonElement>("#editor-replay-import")?.addEventListener("click", () => this.#replayFile?.click());
    root.querySelector<HTMLButtonElement>("#editor-replay-recent")?.addEventListener("click", () => void this.exportRecentReplay());
    root.querySelector<HTMLButtonElement>("#editor-diagnostics-export")?.addEventListener("click", () => void this.exportDiagnostics());
    this.#replayFile?.addEventListener("change", () => {
      const file = this.#replayFile?.files?.[0];
      if (file) void this.importReplay(file);
      if (this.#replayFile) this.#replayFile.value = "";
    });
    root.querySelector<HTMLButtonElement>("#editor-debug-pause")?.addEventListener("click", () => void this.debugCommand("pause"));
    root.querySelector<HTMLButtonElement>("#editor-debug-continue")?.addEventListener("click", () => void this.debugCommand("continue"));
    root.querySelector<HTMLButtonElement>("#editor-debug-into")?.addEventListener("click", () => void this.debugCommand("stepInto"));
    root.querySelector<HTMLButtonElement>("#editor-debug-over")?.addEventListener("click", () => void this.debugCommand("stepOver"));
    root.querySelector<HTMLButtonElement>("#editor-debug-out")?.addEventListener("click", () => void this.debugCommand("stepOut"));
    root.querySelector<HTMLButtonElement>("#editor-watch-add")?.addEventListener("click", () => void this.addWatch());
    this.#watchInput?.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing) return;
      event.preventDefault();
      void this.addWatch();
    });
    this.#previousPage?.addEventListener("click", () => this.changeVariablePage(this.#variableOffset - VARIABLE_PAGE_SIZE));
    this.#nextPage?.addEventListener("click", () => this.changeVariablePage(this.#variableOffset + VARIABLE_PAGE_SIZE));
    this.#filter?.addEventListener("input", () => this.changeVariablePage(0, true));

    this.#sourceSelect?.addEventListener("change", () => { this.#sourceIntentRevision++; this.requestSourceRender(); });
    this.#rawSource?.addEventListener("change", () => { this.#sourceIntentRevision++; this.requestSourceRender(); });
    this.#sourceSave?.addEventListener("click", () => void this.saveSource());
    this.#replRun?.addEventListener("click", () => void this.evaluateRepl());
    this.#replInput?.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing) return;
      event.preventDefault();
      void this.evaluateRepl();
    });
    root.querySelector<HTMLButtonElement>("#editor-repl-clear")?.addEventListener("click", () => {
      if (this.#replOutput) this.#replOutput.textContent = "";
    });
    this.#source?.addEventListener("scroll", () => {
      if (this.#lines) this.#lines.scrollTop = this.#source?.scrollTop ?? 0;
    });
    this.#source?.addEventListener("beforeinput", () => {
      if (this.#source) this.#lineEdit = { text: this.#source.value, start: this.#source.selectionStart, end: this.#source.selectionEnd };
    });
    this.#source?.addEventListener("input", () => {
      if (this.#source) this.updateSourceLines(this.#source.value);
      this.#lineEdit = null;
      this.sourceChanged();
    });
    this.#source?.addEventListener("select", () => this.updateBreakpointGutterAccessibility());
    this.#lines?.addEventListener("click", (event) => void this.toggleBreakpointAt(event));
    this.#lines?.addEventListener("focus", () => this.updateBreakpointGutterAccessibility());
    this.#lines?.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      void this.toggleBreakpointAtLine(this.sourceCaretLine());
    });
    for (const button of root.querySelectorAll<HTMLButtonElement>(".editor-tab-btn")) {
      button.addEventListener("click", () => this.selectTab(root, button.dataset.tab ?? "vars"));
      button.addEventListener("keydown", (event) => this.moveTabFocus(root, button, event));
    }
    this.installResizeHandle();
  }

  private async startReplay(): Promise<void> {
    const replay = this.#replay;
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !replay || !runtime || this.#replayStartBusy || this.#replayImportBusy || this.#replayStopBusy) return;
    this.#replayStartBusy = true;
    if (this.#replayRecord) this.#replayRecord.disabled = true;
    if (this.#replayExport) this.#replayExport.disabled = true;
    if (this.#replayImport) this.#replayImport.disabled = true;
    this.renderDebugger();
    this.renderVariables();
    this.setReplayStatus("Starting replay recorder…");
    let started = false;
    try {
      await replay.start();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || replay !== this.#replay)
        return;
      started = true;
      if (this.#replayRecord) this.#replayRecord.disabled = true;
      if (this.#replayExport) this.#replayExport.disabled = false;
      if (this.#replayImport) this.#replayImport.disabled = replay.recording?.() === true;
      this.setReplayStatus("Recording inputs from the current continuation.");
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay)
        this.setReplayStatus(error instanceof Error ? error.message : String(error));
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay) {
        this.#replayStartBusy = false;
        if (!started) this.resetReplayControls();
        this.renderDebugger();
        this.renderVariables();
      }
    }
  }

  private async stopReplay(): Promise<void> {
    const replay = this.#replay;
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !replay || !runtime || this.#replayStartBusy || this.#replayImportBusy || this.#replayStopBusy) return;
    this.#replayStopBusy = true;
    if (this.#replayRecord) this.#replayRecord.disabled = true;
    if (this.#replayExport) this.#replayExport.disabled = true;
    if (this.#replayImport) this.#replayImport.disabled = true;
    this.renderDebugger();
    this.renderVariables();
    this.setReplayStatus("Finalizing replay…");
    try {
      const notice = await replay.stopAndExport();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || replay !== this.#replay)
        return;
      this.setReplayStatus(notice ?? "Replay exported.");
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay)
        this.setReplayStatus(error instanceof Error ? error.message : String(error));
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay) {
        this.#replayStopBusy = false;
        this.resetReplayControls();
        this.renderDebugger();
        this.renderVariables();
      }
    }
  }

  private async importReplay(file: File): Promise<void> {
    const replay = this.#replay;
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !replay || !runtime || this.#replayStartBusy || this.#replayStopBusy) return;
    if (this.#replayImportBusy) return;
    this.#replayImportBusy = true;
    if (this.#replayRecord) this.#replayRecord.disabled = true;
    if (this.#replayExport) this.#replayExport.disabled = true;
    if (this.#replayImport) this.#replayImport.disabled = true;
    this.renderDebugger();
    this.renderVariables();
    this.setReplayStatus(`Replaying ${file.name}…`);
    try {
      await replay.importAndReplay(file);
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || replay !== this.#replay)
        return;
      this.setReplayStatus("Replay completed without divergence.");
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay)
        this.setReplayStatus(error instanceof Error ? error.message : String(error));
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay) {
        this.#replayImportBusy = false;
        this.resetReplayControls();
        this.renderDebugger();
        this.renderVariables();
      }
    }
  }

  private setReplayStatus(value: string): void {
    if (this.#replayStatus) this.#replayStatus.textContent = value;
  }

  private async exportRecentReplay(): Promise<void> {
    const replay = this.#replay;
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (!replay || !runtime) return;
    try {
      const { steps, bytes } = await replay.exportRecent();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || replay !== this.#replay)
        return;
      this.setReplayStatus(`Exported ${steps} recent steps · ${formatBytes(bytes)}.`);
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay)
        this.setReplayStatus(error instanceof Error ? error.message : String(error));
    }
  }

  private async exportDiagnostics(): Promise<void> {
    const replay = this.#replay;
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (!replay || !runtime) return;
    try {
      await replay.exportDiagnostics();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || replay !== this.#replay)
        return;
      this.setReplayStatus("Redacted diagnostics exported.");
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && replay === this.#replay)
        this.setReplayStatus(error instanceof Error ? error.message : String(error));
    }
  }

  async restoreDebugger(): Promise<void> {
    if (this.#interactionBlocked) {
      this.#debuggerRestorePending = true;
      return;
    }
    this.#debuggerRestorePending = false;
    await this.syncBreakpoints();
  }

  prepareExternalReload(bundle: ProgramBundle): ProgramBundle {
    const candidate = cloneBundle(bundle);
    applySourceEdits(
      bundleSources(candidate),
      this.#draftState.temporaryEdits,
      "",
      this.#sources.memory,
    );
    return candidate;
  }

  async acceptExternalReload(
    bundle: ProgramBundle,
    workspace: EditorSourceWorkspace,
    diagnostics: readonly CompileDiagnostic[],
  ): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !runtime) return;
    const sourceReload = {};
    const sourceIntentRevision = this.#sourceIntentRevision;
    this.#sourceReloads.add(sourceReload);
    this.setSourceReadOnly(true);
    try {
      const previousMemory = this.#sources.memory;
      const previousRaw = this.#sources.raw;
      const previousMemoryIdentity = this.sourceIdentities(previousMemory);
      const previousRawIdentity = this.sourceIdentities(previousRaw);
      const selection = sourceSelection(
        this.#draftState.sourceSelectionOverride ?? this.#sourceSelect?.value ?? "",
        this.#inspection?.frames ?? [],
      );
      const selectedMemoryIndex = selection && !isRawOnlySelection(selection)
        ? this.memorySourceIndex(selection.source)
        : -1;
      const selectedIdentity = selection
        ? isRawOnlySelection(selection)
          ? { raw: true, key: previousRawIdentity.identities[selection.rawIndex] ?? "" }
          : { raw: false, key: previousMemoryIdentity.identities[selectedMemoryIndex] ?? "" }
        : null;
      const breakpointSources = new Map(
        this.#debugState.breakpoints.map((breakpoint) => [
          breakpoint.id,
          previousMemoryIdentity.identities[this.memorySourceIndex(breakpoint.source)] ?? "",
        ]),
      );
      this.#bundle = cloneBundle(bundle);
      this.#workspace = workspace;
      this.#sourceSession.replace(workspace.rawReader ?? null);
      this.#sources = {
        memory: bundleSources(this.#bundle),
        raw: workspaceRawSources(workspace),
      };
      const memoryIdentityRemap = remapSourceIdentityMap(
        previousMemory,
        this.#sources.memory,
        previousMemoryIdentity.identities,
      );
      const rawIdentityRemap = remapSourceIdentityMap(
        previousRaw,
        this.#sources.raw,
        previousRawIdentity.identities,
      );
      this.rekeySourceState(memoryIdentityRemap, rawIdentityRemap);
      this.#diagnostics = [...diagnostics];
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      const renderEditor = this.#panel?.hidden !== true;
      await this.refresh({ render: renderEditor });
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      const nextRawIdentity = this.sourceIdentities(this.#sources.raw);
      this.#debugState.replaceBreakpoints(this.#debugState.breakpoints.flatMap((breakpoint) => {
        if (!breakpointSources.has(breakpoint.id)) return [breakpoint];
        const source = this.runtimeSourceIndexByMemoryIdentity(
          memoryIdentityRemap.get(breakpointSources.get(breakpoint.id) ?? "") ?? "",
        );
        if (source < 0) {
          this.#breakpointDrafts.delete(breakpoint.id);
          this.#appliedBreakpointConditions.delete(breakpoint.id);
          return [];
        }
        breakpoint.source = source;
        return [breakpoint];
      }));
      if (selectedIdentity && sourceIntentRevision === this.#sourceIntentRevision) {
        const source = selectedIdentity.raw
          ? sourceIndexByIdentity(
              nextRawIdentity,
              rawIdentityRemap.get(selectedIdentity.key) ?? "",
            )
          : this.runtimeSourceIndexByMemoryIdentity(
              memoryIdentityRemap.get(selectedIdentity.key) ?? "",
            );
        this.#draftState.setSourceSelectionOverride(source < 0
          ? ""
          : `${selectedIdentity.raw ? "raw" : "source"}:${source}`);
        if (renderEditor) {
          this.renderSourceOptions();
          try {
            await this.renderSource();
          } catch (error) {
            if (!(error instanceof DOMException && error.name === "AbortError")) {
              this.resetSourceEditor("Source content is unavailable.");
              this.setStatus(error instanceof Error ? error.message : String(error));
            }
          }
        }
      }
      await this.syncBreakpoints();
    } finally {
      this.#sourceReloads.delete(sourceReload);
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && !this.#interactionBlocked) this.requestSourceRender();
    }
  }

  reloadSettled(): void {
    if (!this.#interactionBlocked && this.#panel?.hidden !== true && !this.#variablesLoaded && this.tabVisible("vars")) void this.refresh();
  }

  private async debugCommand(command: "pause" | "continue" | "stepInto" | "stepOver" | "stepOut"): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !runtime) return;
    if (this.replayBusy() || this.#replay?.recording?.()) {
      if (this.#debugStatus) this.#debugStatus.textContent = "Replay is running.";
      return;
    }
    const release = this.#replay?.beginDebuggerChange?.();
    try {
      await commandRuntimeDebugger(runtime, command);
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      if (command !== "pause") {
        this.#debugState.setPause(null);
        this.renderDebugger();
      }
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && this.#debugStatus)
        this.#debugStatus.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      release?.();
    }
  }

  private async toggleBreakpointAt(event: MouseEvent): Promise<void> {
    if (this.#interactionBlocked || !this.#runtime || !this.#lines || this.#rawSource?.checked || this.replayBusy()) return;
    const style = getComputedStyle(this.#lines);
    const lineHeight = Number.parseFloat(style.lineHeight);
    const padding = Number.parseFloat(style.paddingTop);
    const line = Math.max(1, Math.floor((event.offsetY + this.#lines.scrollTop - padding) / lineHeight) + 1);
    await this.toggleBreakpointAtLine(line);
  }

  private async toggleBreakpointAtLine(line: number): Promise<void> {
    if (this.#interactionBlocked || !this.#runtime || !Number.isSafeInteger(line) || line < 1 || this.replayBusy()) return;
    if (this.#replay?.recording?.()) {
      this.setStatus("Stop replay recording before changing breakpoints.");
      return;
    }
    const selection = sourceSelection(this.#sourceSelect?.value ?? "", this.#inspection?.frames ?? []);
    if (!selection || isRawOnlySelection(selection) || this.#rawSource?.checked) return;
    const memoryIndex = this.memorySourceIndex(selection.source);
    const source = this.#sources.memory[memoryIndex];
    const key = editorSourceDraftKey(false, this.sourceIdentities(this.#sources.memory), memoryIndex);
    if (!source || !this.matchesRenderedSource(key, this.#sources.memory) || this.sourceText() !== source.text.replace(/\r\n?/g, "\n")) {
      this.setStatus("Apply or undo source changes before changing breakpoints.");
      return;
    }
    const existing = this.#debugState.breakpoints.find((breakpoint) =>
      breakpoint.source === selection.source && breakpoint.line === line
    );
    await this.changeBreakpoint(() => {
      this.#debugState.toggleBreakpoint(selection.source, line);
      if (existing) {
        this.#breakpointDrafts.delete(existing.id);
        this.#appliedBreakpointConditions.delete(existing.id);
      }
    });
  }

  private async changeBreakpoint(change: () => void): Promise<void> {
    if (this.#interactionBlocked || this.replayBusy() || this.#replay?.recording?.()) return;
    const release = this.#replay?.beginDebuggerChange?.();
    try {
      change();
      await this.syncBreakpoints();
    } finally {
      release?.();
    }
  }

  private sourceCaretLine(): number {
    if (this.#largeSource) return this.#largeSource.line;
    if (!this.#source) return 1;
    this.updateSourceLines(this.#source.value);
    return upperBound(this.#lineStarts, this.#source.selectionStart);
  }

  private updateSourceLines(source: string): void {
    const previous = this.#lineSource;
    if (source === previous) return;
    const edit = this.#lineEdit;
    let start: number;
    let end: number;
    let nextEnd: number;
    if (edit?.text === previous && edit.start <= edit.end && edit.end <= previous.length) {
      start = edit.start;
      end = edit.end;
      nextEnd = source.length - (previous.length - end);
      if (nextEnd < start || !source.startsWith(previous.slice(0, start)) || !source.endsWith(previous.slice(end))) {
        this.rebuildSourceLines(source);
        return;
      }
    } else if (source.startsWith(previous)) {
      start = end = previous.length;
      nextEnd = source.length;
    } else if (previous.startsWith(source)) {
      start = source.length;
      end = previous.length;
      nextEnd = start;
    } else {
      this.rebuildSourceLines(source);
      return;
    }
    const first = upperBound(this.#lineStarts, start);
    const last = upperBound(this.#lineStarts, end);
    const added: number[] = [];
    for (let index = source.indexOf("\n", start); index >= 0 && index < nextEnd; index = source.indexOf("\n", index + 1)) {
      added.push(index + 1);
    }
    const shift = nextEnd - end;
    if (first === last && added.length === 0) {
      if (shift) for (let index = first; index < this.#lineStarts.length; index += 1) this.#lineStarts[index]! += shift;
    } else {
      this.#lineStarts = this.#lineStarts.slice(0, first).concat(added, this.#lineStarts.slice(last).map((offset) => offset + shift));
    }
    this.#lineSource = source;
  }

  private rebuildSourceLines(source: string): void {
    const starts = [0];
    for (let index = source.indexOf("\n"); index >= 0; index = source.indexOf("\n", index + 1)) starts.push(index + 1);
    this.#lineSource = source;
    this.#lineStarts = starts;
  }

  private updateBreakpointGutterAccessibility(): void {
    if (!this.#lines || this.#lines.tabIndex < 0) return;
    const selection = sourceSelection(this.#sourceSelect?.value ?? "", this.#inspection?.frames ?? []);
    const line = this.sourceCaretLine();
    const active = Boolean(
      selection &&
        !isRawOnlySelection(selection) &&
        this.#debugState.breakpoints.some(
          (breakpoint) => breakpoint.source === selection.source && breakpoint.line === line,
        ),
    );
    this.#lines.setAttribute("aria-pressed", String(active));
    this.#lines.setAttribute(
      "aria-label",
      `${active ? "Remove" : "Add"} breakpoint at source line ${line}`,
    );
  }

  private async syncBreakpoints(): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !runtime) return;
    try {
      const conditions = this.#debugState.breakpoints.map(({ id, condition, enabled }) => [id, { condition, enabled }] as const);
      const applied = await this.#debugState.syncBreakpoints((breakpoints) =>
        configureRuntimeDebugger(runtime, breakpoints),
      );
      if (!applied || epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      this.#appliedBreakpointConditions.clear();
      for (const [id, condition] of conditions) this.#appliedBreakpointConditions.set(id, condition);
      this.requestSourceRender();
      this.renderDebugger();
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && this.#debugStatus) {
        this.#debugStatus.textContent = error instanceof Error ? error.message : String(error);
        this.renderBreakpoints();
      }
    }
  }

  private async addWatch(): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    const expression = this.#watchInput?.value.trim() ?? "";
    if (this.#interactionBlocked || !runtime || !expression || this.#debugState.watches.has(expression)) return;
    this.#debugState.addWatch(expression);
    if (this.#watchInput) this.#watchInput.value = "";
    await this.evaluateWatches();
    if (epoch === this.#attachmentEpoch && runtime === this.#runtime) this.renderDebugger();
  }

  private async evaluateWatches(): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    if (this.#interactionBlocked || !runtime || !this.#debugState.pause) return;
    await this.#debugState.evaluateWatches((expression) =>
      evaluateRuntimeExpression(runtime, expression),
    );
    if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || this.#interactionBlocked) return;
  }

  private renderDebugger(): void {
    const paused = this.#debugState.pause !== null;
    const replayBusy = this.replayBusy() || this.#replay?.recording?.() === true;
    for (const id of ["editor-debug-continue", "editor-debug-into", "editor-debug-over", "editor-debug-out"]) {
      const button = this.#root.querySelector<HTMLButtonElement>(`#${id}`);
      if (button) button.disabled = this.#interactionBlocked || !paused || replayBusy;
    }
    const pauseButton = this.#root.querySelector<HTMLButtonElement>("#editor-debug-pause");
    if (pauseButton) pauseButton.disabled = this.#interactionBlocked || paused || !this.#runtime || replayBusy;
    if (this.#debugStatus) {
      this.#debugStatus.textContent = this.#debugState.pause
        ? `${this.#debugState.pause.reason} · ${this.#debugState.pause.function} · ${sourceLocation(this.#inspection?.sources ?? [], this.#debugState.pause.span)}${this.#debugState.pause.fault ? ` · ${this.#debugState.pause.fault.code}: ${this.#debugState.pause.fault.message}` : ""}`
        : "Runtime is not paused.";
    }
    this.renderBreakpoints();
    this.renderWatches();
    this.renderVariableDiff();
  }

  private renderBreakpoints(): void {
    if (!this.#breakpointList) return;
    const replayBusy = this.replayBusy() || this.#replay?.recording?.() === true;
    const breakpoints = this.#debugState.breakpoints;
    if (this.#breakpointRows.length === breakpoints.length && breakpoints.length > 0 &&
      this.#breakpointRows.every((row, index) => row.breakpoint === breakpoints[index])) {
      for (const { breakpoint, enabled, condition, remove, label, status } of this.#breakpointRows) {
        enabled.checked = breakpoint.enabled;
        enabled.disabled = this.#interactionBlocked || replayBusy;
        condition.disabled = this.#interactionBlocked || replayBusy;
        if (this.#root.activeElement !== condition) condition.value = this.#breakpointDrafts.get(breakpoint.id) ?? breakpoint.condition ?? "";
        remove.disabled = this.#interactionBlocked || replayBusy;
        label.textContent = `${breakpoint.resolved ? "●" : "○"} ${breakpoint.source}:${breakpoint.line}`;
        this.renderBreakpointConditionStatus(breakpoint, status);
      }
      return;
    }
    this.#breakpointRows = [];
    const fragment = this.#root.createDocumentFragment();
    for (const breakpoint of breakpoints) {
      const row = this.#root.createElement("div");
      row.className = "editor-debug-row";
      const enabled = this.#root.createElement("input");
      enabled.type = "checkbox";
      enabled.checked = breakpoint.enabled;
      enabled.disabled = this.#interactionBlocked || replayBusy;
      enabled.addEventListener("change", () => {
        void this.changeBreakpoint(() => {
          breakpoint.enabled = enabled.checked;
          this.renderBreakpointConditionStatus(breakpoint, status);
        });
      });
      const condition = this.#root.createElement("input");
      condition.type = "text";
      condition.placeholder = "Condition";
      condition.value = this.#breakpointDrafts.get(breakpoint.id) ?? breakpoint.condition ?? "";
      condition.disabled = this.#interactionBlocked || replayBusy;
      const status = this.#root.createElement("span");
      status.id = `editor-breakpoint-condition-${breakpoint.id}`;
      status.style.gridColumn = "1 / -1";
      status.setAttribute("role", "status");
      condition.setAttribute("aria-describedby", status.id);
      const updateDraft = () => {
        if (condition.value.trim() === (breakpoint.condition ?? "")) this.#breakpointDrafts.delete(breakpoint.id);
        else this.#breakpointDrafts.set(breakpoint.id, condition.value);
        this.renderBreakpointConditionStatus(breakpoint, status);
      };
      condition.addEventListener("input", updateDraft);
      condition.addEventListener("change", () => {
        const current = this.#debugState.breakpoints.find(({ id }) => id === breakpoint.id);
        if (!current) return;
        void this.changeBreakpoint(() => {
          current.condition = condition.value.trim() || null;
          this.#breakpointDrafts.delete(current.id);
          this.renderBreakpointConditionStatus(current, status);
        });
      });
      condition.addEventListener("keydown", (event) => {
        if (event.key !== "Enter" || event.isComposing) return;
        event.preventDefault();
        condition.dispatchEvent(new Event("change"));
      });
      const remove = this.#root.createElement("button");
      remove.type = "button";
      remove.textContent = "×";
      remove.title = `Remove ${breakpoint.source}:${breakpoint.line}`;
      remove.disabled = this.#interactionBlocked || replayBusy;
      remove.addEventListener("click", () => {
        void this.changeBreakpoint(() => {
          this.#breakpointDrafts.delete(breakpoint.id);
          this.#appliedBreakpointConditions.delete(breakpoint.id);
          this.#debugState.replaceBreakpoints(this.#debugState.breakpoints.filter(({ id }) => id !== breakpoint.id));
        });
      });
      const label = this.#root.createElement("span");
      label.textContent = `${breakpoint.resolved ? "●" : "○"} ${breakpoint.source}:${breakpoint.line}`;
      this.renderBreakpointConditionStatus(breakpoint, status);
      this.#breakpointRows.push({ breakpoint, enabled, condition, remove, label, status });
      row.append(enabled, label, condition, remove, status);
      fragment.append(row);
    }
    if (!fragment.childNodes.length) fragment.append(statusText(this.#root, "Click a patched source line number to add a breakpoint."));
    this.#breakpointList.replaceChildren(fragment);
  }

  private renderBreakpointConditionStatus(breakpoint: EditorBreakpoint, status: HTMLElement): void {
    const applied = this.#appliedBreakpointConditions.get(breakpoint.id);
    if (!this.#appliedBreakpointConditions.has(breakpoint.id)) {
      status.textContent = "Not applied · Active condition unavailable";
    } else if (this.#breakpointDrafts.has(breakpoint.id) || (applied?.condition !== breakpoint.condition || applied?.enabled !== breakpoint.enabled)) {
      status.textContent = `Not applied · Active: ${applied?.enabled ? (applied.condition ?? "unconditional") : "disabled"}`;
    } else {
      status.textContent = "";
    }
    status.hidden = !status.textContent;
  }

  private renderWatches(): void {
    if (!this.#watchList) return;
    const fragment = this.#root.createDocumentFragment();
    for (const [expression, value] of this.#debugState.watches) {
      const row = this.#root.createElement("div");
      row.className = "editor-debug-row";
      const text = this.#root.createElement("span");
      text.textContent = expression;
      const output = this.#root.createElement("span");
      output.textContent = value.current || "—";
      if (value.previous && value.previous !== value.current) output.title = `Previous: ${value.previous}`;
      const remove = this.#root.createElement("button");
      remove.type = "button";
      remove.textContent = "×";
      remove.addEventListener("click", () => {
        if (this.#interactionBlocked) return;
        this.#debugState.removeWatch(expression);
        this.renderWatches();
      });
      row.append(text, output, remove);
      fragment.append(row);
    }
    if (!fragment.childNodes.length) fragment.append(statusText(this.#root, "No watch expressions."));
    this.#watchList.replaceChildren(fragment);
  }

  private renderVariableDiff(): void {
    if (!this.#variableDiff || !this.tabVisible("debugger")) return;
    const fragment = this.#root.createDocumentFragment();
    if (this.#debugState.pause && this.#previousVariables && this.#pauseVariables) {
      for (const [name, value] of this.#pauseVariables) {
        const previous = this.#previousVariables.get(name);
        if (!previous || formatValue(previous) === formatValue(value)) continue;
        const row = this.#root.createElement("div");
        row.className = "editor-debug-row";
        row.textContent = `${name}: ${formatValue(previous)} → ${formatValue(value)}`;
        fragment.append(row);
        if (fragment.childNodes.length >= 100) break;

      }
    }
    if (!fragment.childNodes.length) fragment.append(statusText(this.#root, "No variable changes since the previous pause."));
    this.#variableDiff.replaceChildren(fragment);
  }

  private tabVisible(tab: string): boolean {
    return this.#panel?.hidden === false && !this.#root.querySelector<HTMLElement>(`#editor-tab-${tab}`)?.hidden;
  }

  private selectTab(root: Document, tab: string): void {
    for (const button of root.querySelectorAll<HTMLButtonElement>(".editor-tab-btn")) {
      const active = button.dataset.tab === tab;
      button.classList.toggle("active", active);
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
    }
    for (const pane of root.querySelectorAll<HTMLElement>(".editor-tab-pane")) {
      pane.hidden = pane.id !== `editor-tab-${tab}`;
    }
    if (!this.#runtime) return;
    if (tab !== "vars") clearTimeout(this.#filterTimer);
    if (tab === "vars") {
      if (this.#variablesLoaded) this.renderVariables();
      else {
        this.#variables?.replaceChildren();
        void this.refresh();
      }
    }
    if (tab === "source") {
      this.renderSourceOptions();
      this.requestSourceRender();
    }
    if (tab === "debugger") this.renderDebugger();
    if (tab === "diagnostics") this.renderDiagnostics();
  }

  private moveTabFocus(
    root: Document,
    current: HTMLButtonElement,
    event: KeyboardEvent,
  ): void {
    const tabs = [...root.querySelectorAll<HTMLButtonElement>(".editor-tab-btn")];
    const index = tabs.indexOf(current);
    if (index < 0) return;
    let next = index;
    if (event.key === "ArrowLeft") next = (index + tabs.length - 1) % tabs.length;
    else if (event.key === "ArrowRight") next = (index + 1) % tabs.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = tabs.length - 1;
    else return;
    event.preventDefault();
    const target = tabs[next];
    if (!target) return;
    this.selectTab(root, target.dataset.tab ?? "vars");
    target.focus();
  }

  private variableFilters(): string[] {
    return (this.#filter?.value ?? "").trim().split(/\s+/u).filter(Boolean);
  }

  private changeVariablePage(offset: number, searching = false): void {
    if (!this.#runtime || !this.#variables) return;
    this.#variableOffset = offset;
    ++this.#refreshEpoch;
    this.#variables.scrollTop = 0;
    if (this.#variablesLoaded && this.#inspection?.hasMoreVariables === undefined && !this.#filter?.value.includes(":")) {
      this.renderVariables();
      return;
    }
    this.#variablesLoaded = false;
    this.#variables.replaceChildren();
    this.updateVariableApplyState();
    if (this.#previousPage) this.#previousPage.disabled = true;
    if (this.#nextPage) this.#nextPage.disabled = true;
    if (searching) {
      clearTimeout(this.#filterTimer);
      this.#filterTimer = setTimeout(() => void this.refresh(), 60);
    } else void this.refresh();
  }

  private renderVariables(): void {
    if (!this.#variables || !this.#inspection) return;
    if (!this.tabVisible("vars") || !this.#variablesLoaded) {
      this.updateVariableApplyState();
      return;
    }
    const offset = this.#variableOffset;
    const full = this.#inspection.hasMoreVariables === undefined;
    const filters = full ? this.variableFilters() : [];
    let skip = full ? offset : 0;
    let more = this.#inspection.hasMoreVariables ?? false;
    const visible: [string, RuntimeValue][] = [];
    for (const entry of this.#inspection.variables) {
      if (filters.length && !filters.some(filter => entry[0].toUpperCase().includes(filter.toUpperCase()))) continue;
      if (skip > 0) {
        skip--;
        continue;
      }
      if (visible.length === VARIABLE_PAGE_SIZE) {
        more = true;
        break;
      }
      visible.push(entry);
    }
    if (this.#variablePager) this.#variablePager.hidden = offset === 0 && !more;
    if (this.#variableRange) this.#variableRange.textContent = visible.length ? `${offset + 1}–${offset + visible.length}` : "";
    const blocked = this.#interactionBlocked || this.#variableMutationPending;
    if (this.#previousPage) this.#previousPage.disabled = blocked || !offset;
    if (this.#nextPage) this.#nextPage.disabled = blocked || !more;
    const nodes: HTMLElement[] = [];
    for (const [name, draft] of this.#draftState.variableDrafts) {
      if (!this.variableDraftUnavailable(name, draft)) continue;
      const notice = this.#root.createElement("div");
      notice.dataset.unavailableVariable = name;
      notice.textContent = `Draft target ${draft.mutationTarget ?? name} is unavailable. `;
      const discard = this.#root.createElement("button");
      discard.type = "button";
      discard.textContent = "Discard draft";
      discard.setAttribute("aria-label", `Discard draft for ${name}`);
      discard.disabled = this.#interactionBlocked || this.#variableMutationPending;
      discard.addEventListener("click", () => {
        this.#draftState.deleteVariableDraft(name);
        this.renderVariables();
      });
      notice.append(discard);
      nodes.push(notice);
    }
    if (!visible.length) nodes.push(statusText(this.#root, "No matching variables."));
    const retained = new Set<string>();
    for (const [name, value] of visible) {
      const draft = this.#draftState.variableDrafts.get(name);
      const resolved = this.#draftTargetValues.get(name);
      const targetValue = draft && resolved?.target === (draft.mutationTarget ?? name) ? resolved.value : undefined;
      const current = formatValue(targetValue ?? value);
      const mutationTarget = this.#inspection.mutationTargets?.get(name) ?? name;
      const targetChanged = draft?.mutationTarget !== undefined && draft.mutationTarget !== mutationTarget;
      let entry = this.#variableRows.get(name);
      const jsonString = draft?.jsonString ?? (entry?.composing ? entry.jsonString : value.type === "string" && current.includes("\r"));
      if (entry && (entry.type !== value.type || entry.target !== mutationTarget)) {
        entry.field.parentElement?.remove();
        entry = undefined;
      }
      if (!entry) {
        const row = this.#root.createElement("label");
        row.className = "editor-var-row";
        const label = this.#root.createElement("span");
        label.className = "editor-var-name";
        label.title = name;
        const field = this.#root.createElement(value.type === "string" ? "textarea" : "input");
        const item = { label, field, target: mutationTarget, jsonString, type: value.type, baseline: current, composing: false };
        field.addEventListener("compositionstart", () => { item.composing = true; });
        field.addEventListener("compositionend", () => { item.composing = false; });
        field.addEventListener("input", () => {
          if (field instanceof HTMLTextAreaElement) field.classList.toggle("multiline", field.value.includes("\n"));
          const latestValue = this.#inspection?.variables.get(name);
          if (!latestValue) return;
          const latestDraft = this.#draftState.variableDrafts.get(name);
          const latestResolved = this.#draftTargetValues.get(name);
          const latestTargetValue = latestDraft && latestResolved?.target === (latestDraft.mutationTarget ?? name) ? latestResolved.value : undefined;
          const latestCurrent = formatValue(latestTargetValue ?? latestValue);
          const latestTarget = this.#inspection?.mutationTargets?.get(name) ?? name;
          const latestTargetChanged = latestDraft?.mutationTarget !== undefined && latestDraft.mutationTarget !== latestTarget;
          const latestDisplay = item.jsonString ? JSON.stringify(latestCurrent) : latestCurrent;
          if (field.value === latestDisplay && (!latestTargetChanged || (latestTargetValue !== null && latestTargetValue !== undefined))) {
            this.#draftState.deleteVariableDraft(name);
            item.baseline = latestCurrent;
          } else {
            this.#draftState.setVariableDraft(name, { text: field.value, baseline: latestDraft?.baseline ?? item.baseline, jsonString: item.jsonString, mutationTarget: latestDraft?.mutationTarget ?? item.target });
          }
          const saved = this.#draftState.variableDrafts.get(name);
          field.classList.toggle("editor-conflict", Boolean(saved && (saved.baseline !== latestCurrent || latestTargetChanged)));
          field.title = latestTargetChanged ? `Draft targets ${saved?.mutationTarget}; the current target is ${latestTarget}.`
            : saved && saved.baseline !== latestCurrent ? `Runtime value changed from ${saved.baseline} to ${latestCurrent}.`
            : item.jsonString ? "Edit this value as a JSON string to preserve carriage returns." : "";
          this.updateVariableApplyState();
        });
        row.append(label, field);
        entry = item;
        this.#variableRows.set(name, entry);
      }
      entry.jsonString = jsonString;
      const { label, field } = entry;
      const readOnly = this.#inspection.readOnlyVariables?.has(name) === true;
      field.readOnly = readOnly;
      const display = draft?.text ?? (jsonString ? JSON.stringify(current) : current);
      if (!entry.composing && field.value !== display) {
        const focused = this.#root.activeElement === field;
        const start = focused ? field.selectionStart : null;
        const end = focused ? field.selectionEnd : null;
        const direction = focused ? field.selectionDirection : null;
        field.value = display;
        if (start !== null && end !== null) field.setSelectionRange(start, end, direction ?? undefined);
      }
      if (!draft && !entry.composing) entry.baseline = current;
      if (field instanceof HTMLTextAreaElement) field.classList.toggle("multiline", field.value.includes("\n"));
      field.disabled = this.#interactionBlocked || this.#variableMutationPending;
      field.classList.toggle("editor-conflict", Boolean(draft && (draft.baseline !== current || targetChanged)));
      field.title = readOnly ? "Read-only variable."
        : targetChanged ? `Draft targets ${draft.mutationTarget}; the current target is ${mutationTarget}.`
        : draft && draft.baseline !== current ? `Runtime value changed from ${draft.baseline} to ${current}.`
        : jsonString ? "Edit this value as a JSON string to preserve carriage returns." : "";
      const labelText = jsonString ? `${name} (JSON)` : name;
      if (label.textContent !== labelText) label.textContent = labelText;
      retained.add(name);
      nodes.push(field.parentElement!);
    }
    for (const [name, entry] of this.#variableRows) {
      if (retained.has(name)) continue;
      entry.field.parentElement?.remove();
      this.#variableRows.delete(name);
    }
    const wanted = new Set(nodes);
    for (const child of [...this.#variables.children]) if (!wanted.has(child as HTMLElement)) child.remove();
    let next: Element | null = null;
    for (let i = nodes.length - 1; i >= 0; i--) {
      const node = nodes[i]!;
      if (node.parentElement !== this.#variables || (node !== this.#root.activeElement?.parentElement && node.nextElementSibling !== next)) this.#variables.insertBefore(node, next);
      next = node;
    }
    this.updateVariableApplyState();
  }

  private variableDraftUnavailable(name: string, draft: EditorDraft): boolean {
    const inspection = this.#inspection;
    const resolved = this.#draftTargetValues.get(name);
    if (resolved?.target === (draft.mutationTarget ?? name)) return resolved.value === null;
    if (!inspection?.variables.has(name)) return true;
    const target = draft.mutationTarget;
    if (!target) return false;
    const [base, indices] = target.split(":", 2);
    if (!base || !indices || !inspection.mutationTargets?.has(base)) return false;
    const count = inspection.variables.get("CHARANUM");
    if (count?.type !== "int") return false;
    const character = Number(indices.split(",", 1)[0]);
    return Number.isSafeInteger(character) && (character < 0 || character >= Number(count.value));
  }

  private async applyVariables(): Promise<void> {
    const runtime = this.#runtime;
    const replay = this.#replay;
    if (this.#interactionBlocked || !this.#variablesLoaded || !canMutateRuntime(runtime) || !runtime || !this.#inspection || !this.#draftState.variableDrafts.size) return;
    if (this.replayBusy()) {
      this.setStatus("Replay is running.");
      return;
    }
    const epoch = this.#attachmentEpoch;
    const drafts = [...this.#draftState.variableDrafts];
    let changes: [string, RuntimeValue][];
    try {
      const targets = new Map<string, { name: string; value: RuntimeValue }>();
      for (const [name, draft] of drafts) {
        if (this.variableDraftUnavailable(name, draft)) {
          throw new Error(`Draft target ${draft.mutationTarget ?? name} is unavailable. Discard the draft.`);
        }
        const original = this.#inspection.variables.get(name) ?? this.#draftTargetValues.get(name)?.value;
        if (!original) throw new Error(`Unknown variable ${name}. Refresh the editor.`);
        const target = draft.mutationTarget ?? name;
        const value = parseVariableValue(name, draft.text, original, draft.jsonString);
        const previous = targets.get(target);
        if (previous && (previous.value.type !== value.type || formatValue(previous.value) !== formatValue(value))) {
          throw new Error(`Drafts for ${previous.name} and ${name} target ${target} with different values.`);
        }
        targets.set(target, { name, value });
      }
      changes = [...targets].map(([target, { value }]) => [target, value]);
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime) {
        this.setStatus(error instanceof Error ? error.message : String(error));
      }
      return;
    }
    this.#variableMutationPending = true;
    this.renderVariables();
    this.setStatus(`Applying ${changes.length} variable change${changes.length === 1 ? "" : "s"}…`);
    try {
      await mutateRuntimeVariables(runtime, changes);
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      const replayReset = replay?.invalidate?.() === true;
      this.#debugState.bumpWatchEpoch();
      for (const [name, draft] of drafts) {
        if (this.#draftState.variableDrafts.get(name) === draft) this.#draftState.deleteVariableDraft(name);
      }
      await this.refresh();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      await this.evaluateWatches();
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      this.renderDebugger();
      this.setStatus(`${changes.length} variable change${changes.length === 1 ? "" : "s"} applied.${replayReset ? " Replay recordings reset." : ""}`);
    } catch (error) {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime) {
        this.setStatus(error instanceof Error ? error.message : String(error));
      }
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime) {
        this.#variableMutationPending = false;
        this.renderVariables();
      }
    }
  }

  private updateVariableApplyState(): void {
    if (this.#variablesApply) {
      this.#variablesApply.disabled =
        !this.#variablesLoaded || this.#interactionBlocked ||
        this.#variableMutationPending ||
        this.replayBusy() ||
        !canMutateRuntime(this.#runtime) ||
        this.#draftState.variableDrafts.size === 0;
    }
  }

  private replayBusy(): boolean {
    return this.#replayImportBusy || this.#replayStopBusy || this.#replay?.busy?.() === true;
  }

  private renderDiagnostics(): void {
    if (!this.#diagnosticsList || this.#panel?.hidden || this.#root.querySelector<HTMLElement>("#editor-tab-diagnostics")?.hidden) return;
    const fragment = this.#root.createDocumentFragment();
    const paths = this.paths(this.#sources.memory);
    if (this.#runtimeFault) {
      const fault = this.#runtimeFault;
      const functionName = fault.function ? ` (${fault.function})` : "";
      const variable = fault.variable
        ? ` · ${fault.variable}${fault.indices.length ? `:${fault.indices.map(String).join(":")}` : ""}`
        : "";
      fragment.append(
        diagnosticRow(
          this.#root,
          "ERROR",
          `${fault.code} ${fault.message}${functionName}${variable}`,
          runtimeFaultLocation(
            fault,
            this.#inspection,
            this.#sources.memory,
          ),
        ),
      );
    }
    for (const diagnostic of this.#diagnostics) {
      fragment.append(
        diagnosticRow(
          this.#root,

          diagnostic.severity.toUpperCase(),
          `${diagnostic.code} ${diagnostic.message}`,
          sourceLocation(paths, diagnostic.span),
        ),
      );
    }
    for (const skipped of this.#inspection?.skippedFunctions ?? []) {
      const reasons = skipped.diagnostics
        .map(({ code, message }) => `${code}: ${message}`)
        .join("; ");
      fragment.append(
        diagnosticRow(
          this.#root,
          "SKIPPED",
          `${skipped.name}: ${reasons}`,
          sourceLocation(paths, skipped.span),
        ),
      );
    }
    for (const event of this.#inspection?.approximations ?? []) {
      fragment.append(
        diagnosticRow(
          this.#root,
          "APPROX",
          `${event.builtin}: ${event.reason} (${String(event.count)} calls)`,
          sourceLocation(this.#inspection?.sources ?? [], event.span),
        ),
      );
    }
    if (!fragment.childNodes.length) {
      const empty = this.#root.createElement("p");
      empty.className = "editor-status";
      empty.textContent = "No diagnostics or compatibility approximations.";
      fragment.append(empty);
    }
    this.#diagnosticsList.replaceChildren(fragment);
  }

  private requestSourceRender(): void {
    void this.renderSource().catch((error: unknown) => {
      if (error instanceof DOMException && error.name === "AbortError") return;
      if (this.#interactionBlocked || !this.#runtime) return;
      this.resetSourceEditor("Source content is unavailable.");
      this.setStatus(error instanceof Error ? error.message : String(error));
    });
  }

  private renderSourceOptions(): void {
    if (!this.#sourceSelect || !this.#inspection || !this.tabVisible("source")) return;
    const preferred = this.#draftState.sourceSelectionOverride ?? this.#sourceSelect.value;
    this.#draftState.setSourceSelectionOverride(undefined);
    const key = JSON.stringify([
      this.#inspection.sources, this.#inspection.sourceOrder,
      this.#inspection.frames.map(({ function: name, span }) => [name, span.source, span.line]),
      this.#sources.memory.map(({ path, layer }) => [path, layer]),
      this.#sources.raw.map(({ path, layer }) => [path, layer]),
      this.#workspace?.rawIndexes, this.#workspace?.rawOnlyIndexes,
    ]);
    if (key === this.#sourceOptionsKey) {
      if (this.#sourceSelect.value !== preferred) this.#sourceSelect.value = preferred;
      if (this.#sourceSelect.selectedIndex < 0 && this.#sourceSelect.options.length) this.#sourceSelect.selectedIndex = 0;
      return;
    }
    const fragment = this.#root.createDocumentFragment();
    this.#inspection.frames.forEach((frame, index) => {
      const path = this.#inspection?.sources[frame.span.source];
      const option = this.#root.createElement("option");
      option.value = `frame:${index}`;
      option.textContent = `${frame.function} — ${path ?? `source ${frame.span.source}`}:${frame.span.line}`;
      fragment.append(option);
    });
    this.#inspection.sources.forEach((path, index) => {
      const option = this.#root.createElement("option");
      option.value = `source:${index}`;
      option.textContent = `Source — ${path}`;
      fragment.append(option);
    });
    for (const index of this.rawSourceOptionIndexes()) {
      const source = this.#sources.raw[index];
      if (!source) continue;
      const option = this.#root.createElement("option");
      option.value = `raw:${index}`;
      option.textContent = `Raw source — ${source.path}`;
      fragment.append(option);
    }
    this.#sourceSelect.replaceChildren(fragment);
    this.#sourceOptionsKey = key;
    if ([...this.#sourceSelect.options].some(({ value }) => value === preferred)) {
      this.#sourceSelect.value = preferred;
    } else {
      this.#sourceSelect.selectedIndex = this.#sourceSelect.options.length ? 0 : -1;
    }
  }

  private rawSourceOptionIndexes(): number[] {
    const inspectionSources = this.#inspection?.sources ?? [];
    const represented = new Set<number>();
    for (let runtimeIndex = 0; runtimeIndex < inspectionSources.length; runtimeIndex += 1) {
      const memoryIndex = this.memorySourceIndex(runtimeIndex);
      if (memoryIndex < 0) continue;
      const rawIndex = sourceIndexByMemoryId(
        this.#sources.raw,
        this.#sources.memory,
        memoryIndex,
        this.#workspace?.rawIndexes,
      );
      if (rawIndex >= 0) represented.add(rawIndex);
    }
    const options = new Set(this.#workspace?.rawOnlyIndexes ?? []);
    for (let index = 0; index < this.#sources.raw.length; index += 1) {
      if (!represented.has(index)) options.add(index);
    }
    return [...options].filter((index) => this.#sources.raw[index] !== undefined).sort((a, b) => a - b);
  }

  private memorySourceIndex(runtimeIndex: number): number {
    const inspectionSources = this.#inspection?.sources;
    const path = inspectionSources?.[runtimeIndex];
    if (!inspectionSources || path === undefined) return -1;
    const ordered = sourceOrderMemoryIndex(this.#inspection, runtimeIndex);
    if (this.#sources.memory[ordered] !== undefined) return ordered;
    const key = sourcePathKey(path);
    const runtimePaths = this.pathsIndex(inspectionSources);
    const memoryPaths = this.pathsIndex(this.paths(this.#sources.memory));
    const runtimeExact = runtimePaths.exact.get(key) ?? [];
    const memoryExact = memoryPaths.exact.get(key) ?? [];
    const exactOrdinal = runtimeExact.indexOf(runtimeIndex);
    if (exactOrdinal >= 0 && memoryExact[exactOrdinal] !== undefined) {
      return memoryExact[exactOrdinal];
    }
    const folded = sourcePathFoldKey(path);
    const runtimeFolded = runtimePaths.folded.get(folded) ?? [];
    const memoryFolded = memoryPaths.folded.get(folded) ?? [];
    return runtimeFolded.length === 1 && memoryFolded.length === 1
      ? memoryFolded[0] ?? -1
      : -1;
  }

  private runtimeSourceIndexByMemoryIdentity(identity: string): number {
    const inspectionSources = this.#inspection?.sources;
    if (!inspectionSources) return -1;
    const memoryIdentity = this.sourceIdentities(this.#sources.memory);
    const memoryIndex = sourceIndexByIdentity(memoryIdentity, identity);
    if (memoryIndex < 0) return -1;
    const ordered = inspectionSources
      .findIndex((_, runtimeIndex) => sourceOrderMemoryIndex(this.#inspection, runtimeIndex) === memoryIndex);
    if (ordered >= 0) return ordered;
    const path = this.#sources.memory[memoryIndex]?.path;
    if (path === undefined) return -1;
    const key = sourcePathKey(path);
    const memoryPaths = this.pathsIndex(this.paths(this.#sources.memory));
    const runtimePaths = this.pathsIndex(inspectionSources);
    const memoryExact = memoryPaths.exact.get(key) ?? [];
    const runtimeExact = runtimePaths.exact.get(key) ?? [];
    const exactOrdinal = memoryExact.indexOf(memoryIndex);
    if (exactOrdinal >= 0 && runtimeExact[exactOrdinal] !== undefined) {
      return runtimeExact[exactOrdinal];
    }
    const folded = sourcePathFoldKey(path);
    const memoryFolded = memoryPaths.folded.get(folded) ?? [];
    const runtimeFolded = runtimePaths.folded.get(folded) ?? [];
    return memoryFolded.length === 1 && runtimeFolded.length === 1
      ? runtimeFolded[0] ?? -1
      : -1;
  }

  private matchesRenderedSource(key: string, sources: readonly ProgramSource[]): boolean {
    const rendered = this.#renderedSourceBaseline;
    return rendered !== null && rendered.epoch === this.#attachmentEpoch &&
      rendered.key === key && rendered.sources === sources &&
      rendered.workspace === this.#workspace && rendered.reader === this.#sourceSession.reader;
  }

  private sourceText(): string {
    return this.#largeSource?.text ?? this.#source?.value ?? "";
  }

  private setSourceText(text: string | Text, key: string, baseline = typeof text === "string" ? text : text.toString()): void {
    if (!this.#source || !this.#lines) return;
    const normalized = typeof text === "string" ? text.replace(/\r\n?/g, "\n") : text;
    const normalizedBaseline = baseline.replace(/\r\n?/g, "\n");
    if (normalized.length >= 256 * 1024 || this.#largeSource?.owns(key)) {
      if (!this.#largeSource) {
        this.#source.hidden = true;
        this.#lines.hidden = true;
        this.#largeSource = new LargeSourceEditor(
          this.#source.parentElement!, normalized, key,
          () => this.sourceChanged(),
          (line) => void this.toggleBreakpointAtLine(line), normalizedBaseline,
        );
      } else {
        this.#largeSource.setSource(normalized, key, normalizedBaseline);
      }
      this.#gutterKey = null;
    } else {
      if (this.#largeSource) this.#gutterKey = null;
      this.#largeSource?.destroy();
      this.#largeSource = null;
      this.#source.hidden = false;
      this.#lines.hidden = false;
      this.#source.value = typeof normalized === "string" ? normalized : normalized.toString();
    }
  }

  private setSourceReadOnly(readOnly: boolean): void {
    if (this.#source) this.#source.readOnly = readOnly;
    this.#largeSource?.setReadOnly(readOnly);
  }

  private sourceChanged(): void {
    this.#sourceIntentRevision++;
    this.captureSourceDraft();
  }

  private async renderSource(): Promise<void> {
    if (!this.#source || !this.#lines || !this.#sourceSelect || !this.tabVisible("source")) return;
    const selection = sourceSelection(this.#sourceSelect.value, this.#inspection?.frames ?? []);
    if (!selection) {
      this.resetSourceEditor("No source selected.");
      return;
    }
    const rawOnly = isRawOnlySelection(selection);
    const memoryIndex = rawOnly ? -1 : this.memorySourceIndex(selection.source);
    const memory = rawOnly ? undefined : this.#sources.memory[memoryIndex];
    const rawIndex = rawOnly
      ? selection.rawIndex
      : sourceIndexByMemoryId(
          this.#sources.raw,
          this.#sources.memory,
          memoryIndex,
          this.#workspace?.rawIndexes,
        );
    const rawMode = rawOnly || Boolean(this.#rawSource?.checked);
    const sourceIndex = rawMode ? rawIndex : memoryIndex;
    const sourceList = rawMode ? this.#sources.raw : this.#sources.memory;
    const sourceIdentity = this.sourceIdentities(sourceList);
    const draftKey = editorSourceDraftKey(rawMode, sourceIdentity, sourceIndex);
    const workspace = this.#workspace;
    if (!this.matchesRenderedSource(draftKey, sourceList)) {
      this.setSourceReadOnly(true);
      if (this.#sourceSave) this.#sourceSave.disabled = true;
      if (this.#sourceMeta) this.#sourceMeta.textContent = "Loading source…";
      this.renderLineNumbers(this.#largeSource ? "" : this.sourceText(), -1, true);
    }
    const readToken = this.#sourceSession.beginRead();
    let raw: ProgramSource | undefined;
    if (rawIndex >= 0 && rawMode) {
      raw = this.#sourceSession.reader
        ? await this.#sourceSession.read(readToken, rawIndex)
        : this.#sources.raw[rawIndex];
    }
    if (
      !this.tabVisible("source") || !this.#sourceSession.isCurrent(readToken) ||
      !workspace || this.#workspace !== workspace ||
      sourceList !== (rawMode ? this.#sources.raw : this.#sources.memory)
    ) return;
    const source = rawMode ? (raw ?? memory) : memory;
    if (!source) {
      this.resetSourceEditor("Source content is unavailable.");
      return;
    }
    const target = rawIndex < 0 ? undefined : this.#workspace?.targets[rawIndex];
    this.#renderedSourceBaseline = {
      epoch: this.#attachmentEpoch,
      key: draftKey,
      text: source.text,
      sources: sourceList,
      workspace,
      reader: readToken.reader,
    };
    const draft = this.#draftState.sourceDrafts.get(draftKey);
    this.setSourceText(draft?.text ?? source.text, draftKey, source.text);
    const conflicted = Boolean(draft && draft.baseline !== source.text);
    this.#source.classList.toggle("editor-dirty", Boolean(draft));
    this.#source.classList.toggle("editor-conflict", conflicted);
    this.#largeSource?.setStatus(Boolean(draft), conflicted);
    const editable =
      !this.#draftState.sourceBusy &&
      this.#sourceReloads.size === 0 &&
      !this.#interactionBlocked &&
      this.#runtime !== null &&
      this.#debugState.pause === null &&
      (!rawMode || Boolean(raw && target?.writable));
    this.setSourceReadOnly(!editable);
    if (this.#sourceSave) {
      this.#sourceSave.disabled = !editable;
      this.#sourceSave.textContent = rawMode ? "Save to source" : "Apply temporarily";
      this.#sourceSave.classList.toggle("editor-dirty", Boolean(draft));
    }
    this.renderLineNumbers(this.#largeSource ? "" : this.sourceText(), rawOnly || Boolean(draft) ? -1 : selection.source, rawMode || Boolean(draft));
    const diagnostics = rawOnly
      ? []
      : this.#diagnostics.filter(({ span }) =>
          !isUnlocatedSpan(span) &&
          span.source === sourceOrderMemoryIndex(this.#inspection, selection.source));
    if (this.#sourceMeta) {
      this.#sourceMeta.textContent = [
        `${rawMode ? `Raw · ${target?.label ?? "read-only"}` : "Patched memory"} · ${source.path}`,
        ...(draft ? [conflicted ? "Unsaved edit · source changed externally" : "Unsaved edit"] : []),
        ...(draft && !rawMode ? ["Apply or undo the draft to change breakpoints. Existing breakpoints remain active."] : []),
        ...diagnostics.map(
          ({ severity, code, message, span }) =>
            `${severity.toUpperCase()} ${code} ${span.line}:${span.column} ${message}`,
        ),
      ].join("\n");
    }
    if (!rawOnly && selection.line > 0 && !draft) {
      if (this.#largeSource) this.#largeSource.selectLine(selection.line);
      else selectLine(this.#source, selection.line);
    }
  }

  private resetSourceEditor(message: string): void {
    this.#sourceSession.cancelRead();
    this.#renderedSourceBaseline = null;
    this.#lineSource = "";
    this.#lineStarts = [0];
    this.#lineEdit = null;
    this.#gutterKey = null;
    if (this.#source) {
      this.setSourceText("", "");
      this.setSourceReadOnly(true);
      this.#source.classList.remove("editor-dirty", "editor-conflict");
    }
    if (this.#sourceSave) {
      this.#sourceSave.disabled = true;
      this.#sourceSave.textContent = "Save to source";
      this.#sourceSave.classList.remove("editor-dirty");
    }
    if (this.#lines) {
      this.#lines.textContent = "";
      this.#lines.classList.remove("debug-enabled");
      this.#lines.tabIndex = -1;
      this.#lines.setAttribute("aria-hidden", "true");

      this.#lines.removeAttribute("role");
      this.#lines.removeAttribute("aria-label");
      this.#lines.removeAttribute("aria-pressed");
    }
    if (this.#sourceMeta) this.#sourceMeta.textContent = message;
  }

  private captureSourceDraft(): void {
    if (!this.#source || !this.#sourceSelect) return;
    const rawChecked = Boolean(this.#rawSource?.checked);
    const editedText = this.#largeSource?.document ?? this.sourceText();
    const selection = sourceSelection(this.#sourceSelect.value, this.#inspection?.frames ?? []);
    if (!selection) return;
    const rawOnly = isRawOnlySelection(selection);
    const rawMode = rawOnly || rawChecked;
    const rawIndex = rawOnly
      ? selection.rawIndex
      : sourceIndexByMemoryId(
          this.#sources.raw,
          this.#sources.memory,
          this.memorySourceIndex(selection.source),
          this.#workspace?.rawIndexes,
        );
    const index = rawMode ? rawIndex : this.memorySourceIndex(selection.source);
    const sources = rawMode ? this.#sources.raw : this.#sources.memory;
    const sourceIdentity = this.sourceIdentities(sources);
    const key = editorSourceDraftKey(rawMode, sourceIdentity, index);
    const rendered = this.#renderedSourceBaseline;
    if (!rendered || !sources[index] || !this.matchesRenderedSource(key, sources)) return;
    const previous = this.#draftState.sourceDrafts.get(key);
    if (this.#largeSource ? this.#largeSource.clean : editedText === rendered.text.replace(/\r\n?/g, "\n")) this.#draftState.deleteSourceDraft(key);
    else {
      this.#draftState.setSourceDraft(key, {
        text: editedText,
        baseline: previous?.baseline ?? rendered.text,
      });
    }
    const dirty = this.#draftState.sourceDrafts.has(key);
    this.#source.classList.toggle("editor-dirty", dirty);
    this.#largeSource?.setStatus(dirty, Boolean(dirty && previous && previous.baseline !== rendered.text));
    this.#sourceSave?.classList.toggle("editor-dirty", dirty);
    this.renderLineNumbers(typeof editedText === "string" ? editedText : "", rawOnly || dirty ? -1 : selection.source, rawMode || dirty);
  }

  private saveSource(): Promise<void> {
    const epoch = this.#attachmentEpoch;
    const revision = this.#sourceIntentRevision;
    const runtime = this.#runtime;
    const rendered = this.#renderedSourceBaseline;
    const selection = this.#sourceSelect?.value;
    const raw = this.#rawSource?.checked;
    const document = this.#largeSource?.document ?? this.#source?.value;
    return coordinateSessionOperation(this.#runtime, async () => {
      if (epoch !== this.#attachmentEpoch) return;
      if (runtime !== this.#runtime || revision !== this.#sourceIntentRevision ||
        rendered !== this.#renderedSourceBaseline || selection !== this.#sourceSelect?.value ||
        raw !== this.#rawSource?.checked || document !== (this.#largeSource?.document ?? this.#source?.value)) {
        this.setStatus("Source changed before the save started. Try again.");
        return;
      }
      await this.saveSourceNow();
    });
  }

  private async saveSourceNow(): Promise<void> {
    const runtime = this.#runtime;
    const replay = this.#replay;
    if (this.#interactionBlocked || !runtime || !this.#bundle || !this.#source || this.#debugState.pause) return;
    const epoch = this.#attachmentEpoch;
    const selection = sourceSelection(
      this.#sourceSelect?.value ?? "",
      this.#inspection?.frames ?? [],
    );
    if (!selection) return;
    const rawOnly = isRawOnlySelection(selection);
    const rawMode = rawOnly || Boolean(this.#rawSource?.checked);
    const memoryIndex = rawOnly ? -1 : this.memorySourceIndex(selection.source);
    const index = rawMode
      ? rawOnly
        ? selection.rawIndex
        : sourceIndexByMemoryId(
            this.#sources.raw,
            this.#sources.memory,
            memoryIndex,
            this.#workspace?.rawIndexes,
          )
      : memoryIndex;
    if (index < 0) return;

    const editedText = this.sourceText();
    const selectionValue = this.#sourceSelect?.value ?? "";
    const ownerWorkspace = this.#workspace;
    const ownerReader = this.#sourceSession.reader;
    const ownerBundle = this.#bundle;
    const sourceList = rawMode ? this.#sources.raw : this.#sources.memory;
    const sourceIdentity = this.sourceIdentities(sourceList);
    const draftKey = editorSourceDraftKey(rawMode, sourceIdentity, index);
    if (!this.matchesRenderedSource(draftKey, sourceList)) {
      this.setStatus("Wait for the selected source to load before saving.");
      return;
    }
    const draft = this.#draftState.sourceDrafts.get(draftKey);
    if (!ownerReader && draft && draft.baseline !== sourceList[index]?.text) {
      this.setStatus("Source changed externally; reload or manually rebase the draft before saving.");
      this.requestSourceRender();
      return;
    }
    this.setStatus(rawMode ? "Reading source…" : "Compiling patched source…");
    const replayRecordDisabled = this.#replayRecord?.disabled ?? true;
    const sourceWriteController = this.#draftState.beginSourceWrite();
    const sourceWriteSignal = sourceWriteController.signal;
    this.setSourceReadOnly(true);
    if (this.#sourceSave) this.#sourceSave.disabled = true;
    if (this.#sourceSelect) this.#sourceSelect.disabled = true;
    if (this.#rawSource) this.#rawSource.disabled = true;
    let rawSources: ProgramSource[];
    let committed = false;
    let uncertainMessage: string | null = null;
    let persistentTarget: EditorSourceTarget | undefined;
    replay?.sourceReloadBusy?.(true);
    if (this.#replayRecord) this.#replayRecord.disabled = true;
    try {
      if (rawMode && ownerReader) {
        const controller = new AbortController();
        this.#sourceReadController = controller;
        const timer = setTimeout(() => controller.abort(new Error("Source read timed out")), 30_000);
        const signal = AbortSignal.any([sourceWriteSignal, controller.signal]);
        try {
          rawSources = await abortableHostWait(ownerReader.readAll(signal), signal);
        } finally {
          clearTimeout(timer);
          if (this.#sourceReadController === controller) this.#sourceReadController = null;
        }
      } else {
        rawSources = cloneSources(this.#sources.raw);
      }
      if (
        sourceWriteSignal.aborted ||
        epoch !== this.#attachmentEpoch ||
        runtime !== this.#runtime ||
        this.#workspace !== ownerWorkspace ||
        this.#sourceSession.reader !== ownerReader ||
        this.#sourceSelect?.value !== selectionValue ||
        this.sourceText() !== editedText
      ) return;
      const source = rawMode ? rawSources[index] : sourceList[index];
      if (draft && draft.baseline !== source?.text) {
        this.setStatus("Source changed externally; reload or manually rebase the draft before saving.");
        this.requestSourceRender();
        return;
      }
      persistentTarget = rawMode ? ownerWorkspace?.targets[index] : undefined;
      if (rawMode && !persistentTarget?.writable) return;
      this.setStatus(rawMode ? "Validating source write…" : "Compiling patched source…");
      const result = await executeSourceOperation({
        runtime,
        bundle: ownerBundle,
        workspace: ownerWorkspace
          ? { ...ownerWorkspace, raw: rawSources }
          : null,
        rawSources,
        rawMode,
        rawOnly,
        sourceIndex: index,
        memorySourceIndex: rawOnly ? -1 : memoryIndex,
        editedText,
        temporaryEdits: this.#draftState.temporaryEdits,
        target: persistentTarget,
        debugMode: ownerBundle.debugMode,
        signal: sourceWriteSignal,
        isOwner: () =>
          epoch === this.#attachmentEpoch &&
          runtime === this.#runtime &&
          this.#workspace === ownerWorkspace &&
          this.#sourceSession.reader === ownerReader,
        isCurrent: () =>
          !this.#interactionBlocked &&
          epoch === this.#attachmentEpoch &&
          runtime === this.#runtime &&
          this.#workspace === ownerWorkspace &&
          this.#sourceSession.reader === ownerReader &&
          this.matchesRenderedSource(draftKey, sourceList) &&
          this.#sourceSelect?.value === selectionValue &&
          this.sourceText() === editedText,
      });
      if (result.stale) return;
      const { candidate, rawSources: updatedRawSources, memorySources } = result;
      committed = result.committed;
      if (
        epoch !== this.#attachmentEpoch ||
        runtime !== this.#runtime ||
        this.#workspace !== ownerWorkspace ||
        this.#sourceSession.reader !== ownerReader
      ) return;
      if (committed && persistentTarget) await replay?.sourceWritten?.(persistentTarget.lastWrite, sourceWriteSignal);
      let cacheWarning: string | null = null;
      if (persistentTarget && ownerReader && ownerWorkspace) {
        try {
          const nextReader = await ownerWorkspace.createRawReader(updatedRawSources, memorySources, sourceWriteSignal);
          if (
            (!committed && sourceWriteSignal.aborted) ||
            epoch !== this.#attachmentEpoch ||
            runtime !== this.#runtime ||
            this.#workspace !== ownerWorkspace ||
            this.#sourceSession.reader !== ownerReader
          ) {
            await nextReader.close().catch(() => undefined);
            return;
          }
          const { raw: _raw, ...lazyWorkspace } = ownerWorkspace;
          this.#sourceSession.replace(nextReader);
          this.#workspace = {
            ...lazyWorkspace,
            rawMetadata: nextReader.metadata,
            rawReader: nextReader,
          };
          this.#sources = { raw: workspaceRawSources(this.#workspace), memory: memorySources };
        } catch (cacheError) {
          if (
            (!committed && sourceWriteSignal.aborted) ||
            epoch !== this.#attachmentEpoch ||
            runtime !== this.#runtime ||
            this.#workspace !== ownerWorkspace ||
            this.#sourceSession.reader !== ownerReader
          ) return;
          this.#sourceSession.replace(null);
          this.#sources = { raw: cloneSources(updatedRawSources), memory: memorySources };
          const { rawReader: _reader, rawMetadata: _metadata, ...workspace } = ownerWorkspace;
          this.#workspace = { ...workspace, raw: this.#sources.raw };
          cacheWarning = `source cache unavailable: ${cacheError instanceof Error ? cacheError.message : String(cacheError)}`;
        }
      } else {
        this.#sources = { raw: ownerReader ? this.#sources.raw : cloneSources(updatedRawSources), memory: memorySources };
      }
      if (
        (!committed && sourceWriteSignal.aborted) ||
        epoch !== this.#attachmentEpoch ||
        runtime !== this.#runtime
      ) return;
      this.#diagnostics = result.diagnostics;
      this.#bundle = candidate;
      this.#draftState.deleteSourceDraft(draftKey);
      if (rawMode) {
        if (!rawOnly) {
          const identities = this.sourceIdentities(memorySources);
          this.#draftState.deleteTemporaryEdit(identities.identities[memoryIndex] ?? "");
        }
      } else {
        const identities = this.sourceIdentities(memorySources);
        this.#draftState.setTemporaryEdit(identities.identities[index] ?? "", editedText);
      }
      if (this.#interactionBlocked) return;
      await this.syncBreakpoints();
      if (
        (!committed && sourceWriteSignal.aborted) ||
        epoch !== this.#attachmentEpoch ||
        runtime !== this.#runtime
      )
        return;
      await this.refresh();
      if (
        sourceWriteSignal.aborted ||
        epoch !== this.#attachmentEpoch ||
        runtime !== this.#runtime
      )
        return;
      await replay?.sourceReloaded?.(candidate);
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      this.setStatus(
        persistentTarget
          ? `Saved to ${persistentTarget.label}. VM state preserved.${cacheWarning ? ` ${cacheWarning}` : ""}`
          : "Temporary edit applied. VM state preserved.",
      );
    } catch (error) {
      uncertainMessage = sourceWriteUncertainMessage(error);
      if (this.#interactionBlocked || epoch !== this.#attachmentEpoch || runtime !== this.#runtime) return;
      if (error instanceof RuntimeCompileError) {
        this.#diagnostics = error.diagnostics;
        this.renderDiagnostics();
        this.requestSourceRender();
        this.setSourceText(editedText, draftKey);
        this.renderLineNumbers(editedText, rawOnly ? -1 : selection.source, rawMode);
      }
      const message = error instanceof Error ? error.message : String(error);
      if (committed && persistentTarget) {
        this.setStatus(
          `Saved to ${persistentTarget.label}, but replay identity refresh failed: ${message}. Refresh the project before replaying.`,
        );
        this.requestSourceRender();
        return;
      }
      if (this.#workspace !== ownerWorkspace || this.#sourceSession.reader !== ownerReader) return;
      this.setStatus(
        error instanceof RuntimeReloadError ? `Restart required: ${message}` : message,
      );
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime) {
        this.#draftState.finishSourceWrite(sourceWriteController);
        replay?.sourceReloadBusy?.(false);
        if (this.#interactionBlocked) {
          this.resetReplayControls();
          if (this.#sourceSelect) this.#sourceSelect.disabled = true;
          if (this.#rawSource) this.#rawSource.disabled = true;
          if (this.#sourceSave) this.#sourceSave.disabled = true;
        } else {
          if (this.#replayRecord) this.#replayRecord.disabled = replayRecordDisabled;
          if (this.#sourceSelect) this.#sourceSelect.disabled = false;
          if (this.#rawSource) this.#rawSource.disabled = false;
          this.resetReplayControls();
          this.requestSourceRender();
        }
      }
      if (uncertainMessage) replay?.sourceWriteUncertain?.(uncertainMessage);
    }
  }

  private renderLineNumbers(source: string, sourceId: number, raw: boolean): void {
    if (!this.#lines) return;
    if (this.#largeSource) {
      const breakpoints = this.#debugState.breakpoints.filter((value) => value.source === sourceId);
      const current = this.#debugState.pause?.span.source === sourceId ? this.#debugState.pause.span.line : -1;
      const key = JSON.stringify([this.#largeSource.lineCount, sourceId, raw, current, breakpoints.map(({ line, resolved }) => [line, resolved])]);
      if (key !== this.#gutterKey) {
        this.#largeSource.setGutter(!raw, current, breakpoints);
        this.#gutterKey = key;
      }
      return;
    }
    this.updateSourceLines(source);
    const count = this.#lineStarts.length;
    const breakpoints = this.#debugState.breakpoints.filter((value) => value.source === sourceId);
    const current = this.#debugState.pause?.span.source === sourceId ? this.#debugState.pause.span.line : -1;
    const key = JSON.stringify([count, sourceId, raw, current, breakpoints.map(({ line, resolved }) => [line, resolved])]);
    if (key !== this.#gutterKey) {
      const markers = new Map<number, string>();
      for (const breakpoint of breakpoints) if (!markers.has(breakpoint.line)) markers.set(breakpoint.line, breakpoint.resolved ? "●" : "○");
      const lines = Array.from({ length: count }, (_, index) => {
        const line = index + 1;
        return `${current === line ? "▶" : markers.get(line) ?? " "} ${line}`;
      });
      this.#lines.textContent = lines.join("\n");
      this.#gutterKey = key;
    }
    this.#lines.classList.toggle("debug-enabled", !raw);
    this.#lines.tabIndex = raw ? -1 : 0;
    this.#lines.setAttribute("aria-hidden", String(raw));
    if (raw) {
      this.#lines.removeAttribute("role");
      this.#lines.removeAttribute("aria-label");
      this.#lines.removeAttribute("aria-pressed");
    } else {
      this.#lines.setAttribute("role", "button");
      this.updateBreakpointGutterAccessibility();
    }
  }

  private async evaluateRepl(): Promise<void> {
    const runtime = this.#runtime;
    const epoch = this.#attachmentEpoch;
    const replInput = this.#replInput;
    const replOutput = this.#replOutput;
    if (this.#interactionBlocked || !runtime || !replInput || !replOutput) return;
    const expression = replInput.value.trim();
    if (!expression) return;
    if (this.#replRun) this.#replRun.disabled = true;
    replInput.disabled = true;
    try {
      const value = await evaluateRuntimeExpression(runtime, expression);
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || this.#interactionBlocked) return;
      this.appendRepl(`${expression}\n${formatValue(value)}`);
      replInput.value = "";
    } catch (error) {
      if (epoch !== this.#attachmentEpoch || runtime !== this.#runtime || this.#interactionBlocked) return;
      const message =
        error instanceof RuntimeEvaluationError
          ? error.message
          : error instanceof Error
            ? error.message
            : String(error);
      this.appendRepl(`${expression}\n! ${message}`);
    } finally {
      if (epoch === this.#attachmentEpoch && runtime === this.#runtime && !this.#interactionBlocked) {
        replInput.disabled = false;
        if (this.#replRun) this.#replRun.disabled = false;
        replInput.focus();
      }
    }
  }

  private appendRepl(entry: string): void {
    if (!this.#replOutput) return;
    this.#replOutput.textContent += `${this.#replOutput.textContent ? "\n\n" : ""}> ${entry}`;
    this.#replOutput.scrollTop = this.#replOutput.scrollHeight;
  }

  private installResizeHandle(): void {
    if (!this.#panel || this.#panel.querySelector(".editor-resize-handle")) return;
    const handle = this.#root.createElement("div");
    handle.className = "editor-resize-handle";
    handle.tabIndex = 0;

    handle.setAttribute("role", "separator");
    handle.setAttribute("aria-orientation", "vertical");
    handle.setAttribute("aria-label", "Resize editor");
    const limits = (): [number, number] => {
      const viewport = this.#root.defaultView?.innerWidth ?? innerWidth;
      return [320, Math.max(320, viewport - 320)];
    };
    const setWidth = (value: number): void => {
      const [minimum, maximum] = limits();
      const width = Math.max(minimum, Math.min(maximum, Math.round(value)));
      this.#app?.style.setProperty("--editor-width", `${width}px`);
      handle.setAttribute("aria-valuemin", String(minimum));
      handle.setAttribute("aria-valuemax", String(maximum));
      handle.setAttribute("aria-valuenow", String(width));
      handle.setAttribute("aria-valuetext", `${width} pixels`);
    };
    const currentWidth = (): number => {
      const value = Number.parseFloat(
        this.#app?.style.getPropertyValue("--editor-width") ?? "",
      );
      if (Number.isFinite(value)) return value;
      const panelWidth = this.#panel?.getBoundingClientRect().width ?? 0;
      return panelWidth > 0
        ? panelWidth
        : (this.#root.defaultView?.innerWidth ?? innerWidth) * 0.42;
    };
    this.#clampEditorWidth = () => setWidth(currentWidth());
    this.#clampEditorWidth();
    handle.addEventListener("pointerdown", (event) => {
      handle.setPointerCapture(event.pointerId);
      handle.classList.add("dragging");
    });
    handle.addEventListener("pointermove", (event) => {
      if (!handle.hasPointerCapture(event.pointerId)) return;
      const viewportWidth = this.#root.defaultView?.innerWidth ?? innerWidth;
      setWidth(viewportWidth - event.clientX);
    });
    const release = (event: PointerEvent) => {
      if (handle.hasPointerCapture(event.pointerId)) handle.releasePointerCapture(event.pointerId);
      handle.classList.remove("dragging");
    };
    handle.addEventListener("pointerup", release);
    handle.addEventListener("pointercancel", release);
    handle.addEventListener("keydown", (event) => {
      const [minimum, maximum] = limits();
      let width = currentWidth();
      if (event.key === "ArrowLeft") width += 24;
      else if (event.key === "ArrowRight") width -= 24;
      else if (event.key === "Home") width = minimum;
      else if (event.key === "End") width = maximum;
      else return;
      event.preventDefault();
      setWidth(width);
    });
    this.#panel.prepend(handle);
  }

  private startEditorWidthTracking(): void {
    const view = this.#root.defaultView;
    if (!view || this.#editorResizeWindow === view) return;
    this.stopEditorWidthTracking();
    this.#editorResizeWindow = view;
    view.addEventListener("resize", this.onEditorResize);
  }

  private stopEditorWidthTracking(): void {
    this.#editorResizeWindow?.removeEventListener("resize", this.onEditorResize);
    this.#editorResizeWindow = null;
  }

  private readonly onEditorResize = (): void => this.#clampEditorWidth?.();

  private clearRenderedState(): void {
    this.#lineSource = "";
    this.#lineStarts = [0];
    this.#lineEdit = null;
    this.#gutterKey = null;
    this.#sourceOptionsKey = null;
    clearTimeout(this.#filterTimer);
    this.#variableOffset = 0;
    this.#variablesLoaded = false;
    if (this.#variablePager) this.#variablePager.hidden = true;
    this.#variableRows.clear();
    this.#variables?.replaceChildren();
    this.#sourceSelect?.replaceChildren();
    if (this.#sourceSelect) this.#sourceSelect.disabled = this.#runtime === null;
    if (this.#rawSource) {
      this.#rawSource.checked = false;
      this.#rawSource.disabled = this.#runtime === null;
    }
    if (this.#source) {
      this.setSourceText("", "");
      this.setSourceReadOnly(true);
      this.#source.classList.remove("editor-dirty", "editor-conflict");
    }
    if (this.#lines) {
      this.#lines.textContent = "";
      this.#lines.classList.remove("debug-enabled");
      this.#lines.tabIndex = -1;
      this.#lines.setAttribute("aria-hidden", "true");
      this.#lines.removeAttribute("role");
      this.#lines.removeAttribute("aria-label");
      this.#lines.removeAttribute("aria-pressed");
    }
    if (this.#sourceMeta) this.#sourceMeta.textContent = "";
    if (this.#sourceSave) {
      this.#sourceSave.disabled = true;
      this.#sourceSave.classList.remove("editor-dirty");
    }
    if (this.#replInput) this.#replInput.disabled = this.#runtime === null;
    if (this.#replRun) this.#replRun.disabled = this.#runtime === null;
    this.#replOutput?.replaceChildren();
    this.#diagnosticsList?.replaceChildren();
    this.#breakpointList?.replaceChildren();
    this.#watchList?.replaceChildren();
    this.#variableDiff?.replaceChildren();
    if (this.#debugStatus) this.#debugStatus.textContent = "";
    if (this.#replayStatus) this.#replayStatus.textContent = "";
  }

  private setStatus(value: string): void {
    if (this.#status) this.#status.textContent = value;
  }

  private sourceIdentities(sources: readonly ProgramSource[]): ReturnType<typeof indexSourceIdentities> {
    let index = this.#identityIndexes.get(sources);
    if (!index) {
      index = indexSourceIdentities(sources);
      this.#identityIndexes.set(sources, index);
    }
    return index;
  }

  private rekeySourceState(
    memory: ReadonlyMap<string, string>,
    raw: ReadonlyMap<string, string>,
  ): void {
    const remapDrafts = (prefix: "memory" | "raw", identities: ReadonlyMap<string, string>): void => {
      for (const [oldIdentity, nextIdentity] of identities) {
        if (oldIdentity === nextIdentity) continue;
        const oldKey = `${prefix}\u0000${oldIdentity}`;
        const nextKey = `${prefix}\u0000${nextIdentity}`;
        const draft = this.#draftState.sourceDrafts.get(oldKey);
        if (draft && !this.#draftState.sourceDrafts.has(nextKey)) {
          this.#draftState.setSourceDraft(nextKey, draft);
        }
        if (draft) this.#draftState.deleteSourceDraft(oldKey);
      }
    };
    remapDrafts("memory", memory);
    remapDrafts("raw", raw);
    for (const [oldIdentity, nextIdentity] of memory) {
      if (oldIdentity === nextIdentity) continue;
      const value = this.#draftState.temporaryEdits.get(oldIdentity);
      if (value !== undefined && !this.#draftState.temporaryEdits.has(nextIdentity)) {
        this.#draftState.setTemporaryEdit(nextIdentity, value);
      }
      if (value !== undefined) this.#draftState.deleteTemporaryEdit(oldIdentity);
    }
  }

  private paths(sources: readonly ProgramSource[]): readonly string[] {
    let paths = this.#sourcePaths.get(sources);
    if (!paths) {
      paths = sources.map(({ path }) => path);
      this.#sourcePaths.set(sources, paths);
    }
    return paths;
  }

  private pathsIndex(paths: readonly string[]): SourcePathIndex {
    let index = this.#pathIndexes.get(paths);
    if (!index) {
      index = { exact: new Map(), folded: new Map() };
      for (const [position, path] of paths.entries()) {
        for (const [map, key] of [[index.exact, sourcePathKey(path)], [index.folded, sourcePathFoldKey(path)]] as const) {
          const matches = map.get(key);
          if (matches) matches.push(position);
          else map.set(key, [position]);
        }
      }
      this.#pathIndexes.set(paths, index);
    }
    return index;
  }
}



function formatValue(value: RuntimeValue): string {
  if (value.type === "empty") return "";
  return String(value.value);
}


function formatBytes(value: number): string {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KiB`;
  return `${(value / (1024 * 1024)).toFixed(1)} MiB`;
}

function parseVariableValue(name: string, text: string, original: RuntimeValue, jsonString = false): RuntimeValue {
  if (original.type === "string") {
    if (!jsonString) return { type: "string", value: text };
    let value: unknown;
    try { value = JSON.parse(text); } catch { throw new Error(`${name} requires a valid JSON string.`); }
    if (typeof value !== "string") throw new Error(`${name} requires a valid JSON string.`);
    return { type: "string", value };
  }
  if (original.type !== "int") {
    throw new Error(`${name} has no editable runtime value.`);
  }
  if (!/^[+-]?\d+$/.test(text.trim())) {
    throw new Error(`${name} requires a decimal integer.`);
  }
  const value = BigInt(text.trim());
  if (value < -(1n << 63n) || value > (1n << 63n) - 1n) {
    throw new Error(`${name} is outside the signed 64-bit range.`);
  }
  return { type: "int", value };
}

function sourceIndexByMemoryId(
  sources: readonly ProgramSource[],
  memory: readonly ProgramSource[],
  id: number,
  rawIndexes?: readonly number[],
): number {
  const mapped = rawIndexes?.[id];
  if (mapped !== undefined) return sources[mapped] ? mapped : -1;
  const memoryIdentity = indexSourceIdentities(memory).identities[id] ?? "";
  const sourceIdentity = remapSourceIdentityMap(memory, sources, [memoryIdentity]).get(memoryIdentity) ?? "";
  return sourceIndexByIdentity(indexSourceIdentities(sources), sourceIdentity);
}

function workspaceRawSources(workspace: EditorSourceWorkspace): ProgramSource[] {
  if (workspace.raw) return cloneSources(workspace.raw);
  const metadata = workspace.rawMetadata ?? workspace.rawReader?.metadata ?? [];
  return metadata.map(({ path, layer }) => ({ path, layer, text: "" }));
}


function sourceSelection(
  value: string,
  frames: readonly RuntimeFrame[],
): SourceSelection | null {
  const [type, rawIndex] = value.split(":", 2);
  const index = Number(rawIndex);
  if (!Number.isSafeInteger(index) || index < 0) return null;
  if (type === "raw") return { rawIndex: index };
  if (type === "source") return { source: index, line: 0 };
  const frame = type === "frame" ? frames[index] : undefined;
  return frame ? { source: frame.span.source, line: frame.span.line } : null;
}

function sourcePathKey(path: string): string {
  return path.replaceAll("\\", "/");
}

function sourcePathFoldKey(path: string): string {
  return foldPath(sourcePathKey(path));
}

interface SourcePathIndex {
  readonly exact: Map<string, number[]>;
  readonly folded: Map<string, number[]>;
}

type SourceSelection =
  | { source: number; line: number }
  | { rawIndex: number };

function isRawOnlySelection(
  selection: SourceSelection,
): selection is Extract<SourceSelection, { rawIndex: number }> {
  return "rawIndex" in selection;
}

function selectLine(source: HTMLTextAreaElement, line: number): void {
  const rows = source.value.split("\n");
  const start = rows.slice(0, line - 1).reduce((length, row) => length + row.length + 1, 0);
  const end = start + (rows[line - 1]?.length ?? 0);
  source.setSelectionRange(start, end);
  const style = getComputedStyle(source);
  const lineHeight = Number.parseFloat(style.lineHeight);
  const fontSize = Number.parseFloat(style.fontSize);
  const pixels = Number.isFinite(lineHeight) && lineHeight > 0
    ? lineHeight
    : Number.isFinite(fontSize) && fontSize > 0
      ? fontSize * 1.45
      : 0;
  if (pixels > 0) source.scrollTop = Math.max(0, (line - 4) * pixels);
}

function diagnosticRow(root: Document, kind: string, message: string, location: string): HTMLElement {
  const row = root.createElement("div");
  row.className = "editor-diagnostic-row";
  const kindElement = root.createElement("span");
  kindElement.className = "editor-diagnostic-kind";
  kindElement.textContent = kind;
  const messageElement = root.createElement("span");
  messageElement.className = "editor-diagnostic-message";
  messageElement.textContent = message;
  const locationElement = root.createElement("span");
  locationElement.className = "editor-diagnostic-location";
  locationElement.textContent = location;
  locationElement.title = location;
  row.append(kindElement, messageElement, locationElement);
  return row;
}

function statusText(root: Document, value: string): HTMLElement {
  const text = root.createElement("p");
  text.className = "editor-status";
  text.textContent = value;
  return text;
}

function editorSourceDraftKey(
  raw: boolean,
  identities: ReturnType<typeof indexSourceIdentities>,
  index: number,
): string {
  return `${raw ? "raw" : "memory"}\u0000${identities.identities[index] ?? ""}`;
}

function upperBound(values: readonly number[], value: number): number {
  let low = 0;
  let high = values.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (values[middle]! <= value) low = middle + 1;
    else high = middle;
  }
  return low;
}

function sourceWriteUncertainMessage(error: unknown): string | null {
  const errors = error instanceof AggregateError ? [error, ...error.errors] : [error];
  const uncertain = errors.find((value) => value instanceof Error && value.name === "SourceWriteUncertainError");
  return uncertain instanceof Error ? uncertain.message : null;
}

function canMutateRuntime(runtime: RuntimeController | null): boolean {
  if (!runtime) return false;
  let state: RuntimeState;
  try {
    state = runtimeState(runtime);
  } catch {
    return false;
  }
  return state === "waitingInput" || state === "paused" || state === "halted";
}


function sourceLocation(sources: readonly string[], span: RuntimeSpan): string {
  if (isUnlocatedSpan(span)) return "project";
  return `${sources[span.source] ?? `source ${span.source}`}:${span.line}:${span.column}`;
}

function sourceOrderMemoryIndex(
  inspection: RuntimeInspection | null,
  runtimeIndex: number,
): number {
  const mapped = inspection?.sourceOrder?.[runtimeIndex];
  return typeof mapped === "number" && Number.isSafeInteger(mapped) && mapped >= 0
    ? mapped
    : runtimeIndex;
}

function runtimeFaultLocation(
  fault: RuntimeFault,
  inspection: RuntimeInspection | null,
  memorySources: readonly ProgramSource[],
): string {
  if (isUnlocatedSpan(fault.span)) return "project";
  const path = inspection?.sources[fault.span.source] ??
    memorySources[sourceOrderMemoryIndex(inspection, fault.span.source)]?.path;
  return `${path ?? `source ${fault.span.source}`}:${fault.span.line}:${fault.span.column}`;
}
