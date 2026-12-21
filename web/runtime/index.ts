import { createDesktopPage } from "./desktop-page.js";
import {
  ConsoleModel,
  ConsoleRenderer,
  type ConsoleSnapshot,
} from "./console-model.js";
import { observeConsoleViewport } from "./console-viewport.js";
import { createConsoleLayoutMeasure } from "./console-layout.js";
import { createConsoleFontController } from "./console-font.js";
import { bindExtensionPanel, renderExtensionPanel, setExtensionPanelGame, setExtensionPanelOpen, showExtensionUrl } from "./extension-panel.js";
import { createRecentSelectionUi } from "./recent-selection-ui.js";
import { createQuickShortcuts } from "./quick-shortcuts.js";
import { formatLoadReport, formatLoadReportDetails } from "./load-report.js";
import { findGames } from "./game-library.js";
import { openGameZip } from "./zip-library.js";
import { bindZipLibrary, zipGameName } from "./zip-library-ui.js";
import { downloadFile, openSaveManager } from "./save-manager.js";
import { chooseGame } from "./game-picker.js";
import { ProjectSelectionLease, SelectionOperation } from "./selection-operation.js";
import { HotReloadTransaction } from "./hot-reload-transaction.js";
import { coordinateSessionOperation } from "./session-operations.js";
import { LaunchTiming, LocalReadTiming } from "./launch-timing.js";
import { LocalSourceCache } from "./local-source-cache.js";
import { createLaunchTransaction } from "./launch-transaction.js";
import type { RuntimeLoadReport } from "./runtime-types.js";
import type { WorkerCompileProgress } from "./transport.js";
import { ReplaySession } from "./replay-session.js";
import type { LaunchSource, RecentLaunch, RememberedSource } from "./recent-selection-store.js";
import { normalizeSources, normalizeUnknownSource, sourcesEqual } from "./recent-selection-store.js";
import { InputCountdown } from "./input-countdown.js";
import { KeyNavigation } from "./key-navigation.js";
import {
  parseInputMacroSteps,
  runInputMacroSteps,
  type InputMacroStep,
} from "./input-macro.js";
import {
  RuntimeCompileError,
  RuntimeReloadError,
  configureRuntimeDebugger,
  drainRuntimeHostMutations,
  failRuntimeReloadRollback,
  hotkeyAvailable,
  invalidateRuntimeHostVariables,
  overrideRuntimeHostLine,
  pauseRuntimeForSelection,
  runtimeConsoleDisplay,
  runtimeHostLineString,
  runtimeState,
  runtimeInputCountdown,
  runtimeInputTimeoutRemaining,
  runtimeInputTimerHeld,
  holdRuntimeInputTimer,
  runtimeDebuggerBreakpoints,
  syncRuntimeHostVariables,
  submitMouseInput,
  submitHotkeyInput,
  snapshotRuntime,
  snapshotRuntimeForQuickSave,
  prepareRuntimeReplayRollback,
  restoreRuntime,
  runtimeReplaySharedMemoryNextHandle,
  restoreRuntimeReplaySharedMemoryNextHandle,
  clearRuntimeMacroMessageSkip,
  submitPrimitiveInput,
  type RuntimeController,
  type RuntimeSelectionPause,
} from "./controller.js";
import {
  extensionCollectionEntries,
  assertExtensionTarget,
  discoverEnabledManifests,
  discoverExtensionPackages,
  type ExtensionOverride,
  loadExtensionSources,
  type ExtensionManifest,
  type ExtensionSource,
  type LoadedExtensionSelection,
  type LoadedExtensionSource,
} from "./extension.js";
import { sourceWorkspace, extensionProvider, extensionQuickScope, quickContinuationScope } from "./extension-runtime.js";
import { configuredSource, installedLibrary, manageExtensions } from "./extension-manager.js";
import { compareUtf8, ExtensionPatchError } from "./extension-patch.js";
import { ExtensionConfigurationError } from "./extension-manifest.js";
import { extensionLibrary } from "./extension-library.js";
import {
  extensionSummary,
  extensionWarnings,
  resourceConflicts,
  showExtensionReport,
  type ExtensionReport,
  type ExtensionSummary,
} from "./extension-report.js";
import {
  ProjectHost,
  createMemoryOverlayBudget,
  createMemoryWriteOverlay,
  replaceMemoryWriteOverlay,
  scanProviderBundleSnapshot,
  type MemoryWriteOverlay,
} from "./project.js";
import { outputLogBytes } from "./output-log.js";
import { overlayPathKey } from "./provider-paths.js";
import { createScanStatus, type RevisionOptions } from "./scan-status.js";
import type { ProjectScanOptions } from "./project-scan.js";
import type { SourceWriteReceipt } from "./editor-source-types.js";
import {
  createUrlProvider,
  LocalFileProvider,
  ScopedFileProvider,
  providerResourceRevision,
  providerResourceInventory,
  captureProjectRevision,
  captureProviderFileRevision,
  providerSourceReceiptMatches,
  projectResourceOverlayInventory,
  replayResourceInventoriesMatch,
  withProviderWriteLock,
  type FileProvider,
  type ProviderRequestOptions,
  type ProviderScanReceipt,
  type ResourceInventory,
} from "./provider.js";
import { api } from "./public.js";
import { createProjectQuickStorage } from "./quick-store.js";
import { InputState, type PrimitiveInput } from "./input-state.js";
import {
  ReplayResourceMismatchError,
  projectedReplayProjectFingerprint,
  runtimeProjectFingerprint,
  runtimeProjectFingerprintWithInventory,
  runtimeReplayProjectFingerprint,
  runtimeResourceFingerprint,
} from "./project-fingerprint.js";
import { createQuickUi, type QuickUiSession } from "./quick-ui.js";
import type { QuickPrompt } from "./continuation.js";
import { encodePacket, PROTOCOL_VERSION } from "./protocol.js";
import { abortableHostWait as abortable } from "./runtime-helpers.js";
import {
  RuntimeEditor,
  type EditorReplayActions,
  type EditorSourceWorkspace,
} from "./editor.js";
import {
  ReplayCancellationError,
  ReplayIdentityStore,
  ReplayRecorder,
  ReplayGraphicsBackup,
  createReplayBoundary,
  decodeReplayFile,
  digest,
  encodeReplay,
  restoreReplayMemoryOverlay,
  runReplayTransaction,
  snapshotReplayMemoryOverlay,
  type ReplayDocument,
  type ReplayInput,
} from "./replay.js";
import { createRedactedDiagnostics } from "./diagnostics.js";
import { DebugOutput } from "./debug-output.js";
import {
  createRuntimeHostAdapter,
} from "./runtime-host-adapter.js";
import { createLaunchSession, createPreparedLaunchRuntime, type PreparedLaunchRuntime } from "./launch-session.js";
import {
  createActiveGame,
  type ActiveGame,
} from "./active-game.js";
import type {
  CompileDiagnostic,
  ProgramBundle,
  OutputOp,
  RuntimeFault,
  ConsoleDisplay,
  VmEvent,
} from "./protocol.js";
import { createSettingsController } from "./settings-ui.js";
import { flushSettingsWrites } from "./settings-store.js";
import {
  app,
  applyExtensionUrl,
  backgroundCanvas,
  clearExtension,
  clientBackgroundBack,
  clientBackgroundFront,
  consoleElement,
  consoleSize,
  copyConsole,
  debugMode,
  launchTimings,
  debugOutput,
  debugPanel,
  extensionLabel,
  extensionUrl,
  extensionUrlMode,
  selectedProject,
  startProject,
  folderPanel,
  hotReloadPoll,
  localResourcePoll,
  hotReloadSetting,
  hotReloadToggle,
  input,
  inputForm,
  inputToggle,
  islandElement,
  maxConsoleLines,
  maximizeConsoleHeight,
  memoryOnly,
  openSettings,
  playfield,
  projectSelect,
  quickLoad,
  quickMode,
  quickSave,
  resetConsoleSize,
  rollingReplay,
  select,
  selectExtension,
  send,
  settingsForm,
  settingsPanel,
  showConsoleSize,
  sourceUrl,
  status,
  toolbar,
  toolbarSelect,
  urlForm,
  urlMode,
  urlPanel,
} from "./dom.js";

globalThis.Brera = api;
let executionProgress = 0;
let consoleRenderFrame: number | null = null;
let defaultConsoleBackground = 0;
let model = new ConsoleModel(expandOutputRule);
const consoleLayoutMeasure = consoleElement ? createConsoleLayoutMeasure(consoleElement) : null;
model.setLayoutMeasure(consoleLayoutMeasure);
let modelGeneration = 0;
const outputLogWriteTails = new WeakMap<
  RuntimeController,
  Map<string, Promise<void>>
>();
const debug = new DebugOutput(debugPanel, debugOutput);
const editor = new RuntimeEditor(document, () => {
  setSettingsOpen(false);
  if (app?.classList.contains("extensions-open")) setExtensionPanelOpen(false);
}, () => viewport?.sync());
let pendingTextBoxPosition: readonly [number, number, number] | null = null;
let activeTextBoxPosition: readonly [number, number, number] | null = null;
let submittedTextBoxPosition: { runtime: RuntimeController; generation: bigint | number; position: readonly [number, number, number] | null } | null = null;
let textBoxRevision = 0;
const renderer = consoleElement
  ? new ConsoleRenderer(consoleElement, { onInput: submitConsoleMouse })
  : null;
const islandRenderer = islandElement
  ? new ConsoleRenderer(islandElement, { onInput: submitConsoleMouse })
  : null;
const inputState = consoleElement
  ? new InputState(
      window,
      consoleElement,
      submitPrimitiveEvent,
      handleHotkeyInput,
      [consoleElement, ...(playfield ? [playfield] : [])],
    )
  : null;
const viewport = consoleElement
  ? observeConsoleViewport(consoleElement, (columns, size, expandRule, fontsChanged) => {
      consoleLayoutMeasure?.refresh(fontsChanged);
      model.setColumns(columns);
      model.setRuleExpander(expandRule);
      queueMicrotask(() => {
        const runtime = currentRuntime();
        if (runtime) invalidateRuntimeHostVariables(runtime);
      });
      renderer?.setWrapOptions(model.physicalWrapOptions);
      islandRenderer?.setWrapOptions(model.physicalWrapOptions);
      scheduleConsoleRender();
      if (consoleSize) consoleSize.value = size;
      positionConsoleSize();
      if (resetConsoleSize) {
        resetConsoleSize.disabled =
          consoleElement?.style.width === "" && consoleElement?.style.height === "";
      }
      if (activeTextBoxPosition) applyTextBoxPosition(activeTextBoxPosition);
    })
  : null;
const playfieldObserver = playfield ? new ResizeObserver(positionConsoleSize) : null;
if (playfield && playfieldObserver) playfieldObserver.observe(playfield);
const toolbarObserver = toolbar && settingsPanel
  ? new ResizeObserver(() => positionSettingsPanel())
  : null;
if (toolbar && toolbarObserver) toolbarObserver.observe(toolbar);
type ActiveProjectSource = {
  provider: FileProvider;
  name: string;
  extensions: readonly ExtensionSource[];
  automaticPackages: NonNullable<LaunchSource["packages"]>;
};
type ActiveGameRecord = ActiveGame<ActiveProjectSource, ReloadWatch>;
let activeGame: ActiveGameRecord | null = null;

function currentRuntime(): RuntimeController | null {
  return activeGame?.runtime ?? null;
}

function currentRuntimeEpoch(): number {
  return activeGame?.runtimeEpoch ?? 0;
}
const replayRecorder = new ReplayRecorder();
const rollingReplayRecorder = new ReplayRecorder();
let replayDebuggerChanges = 0;
let replayDebuggerRevision = 0;
let replayFingerprint = "";
const replayIdentityStore = new ReplayIdentityStore<ProgramBundle>();
let rollingPreparation: {
  readonly game: ActiveGameRecord;
  readonly identity: NonNullable<typeof replayIdentityStore.current>;
  readonly controller: AbortController;
  readonly promise: ReturnType<typeof runtimeReplayProjectFingerprint>;
} | null = null;
const replaySession = new ReplaySession(memoryOnly, updateInputAvailability);
const memoryWriteOverlays = new Map<string, MemoryWriteOverlay>();
const memoryWriteBudget = createMemoryOverlayBudget();
let activeInput: Extract<VmEvent, { type: "needInput" }> | null = null;
let inputExpiryTimer: number | null = null;
let inputExpiryRuntime: RuntimeController | null = null;
let inputExpiryRuntimeEpoch: number | null = null;
let inputExpiryGeneration: string | null = null;
let inputExpiryElapsed = false;
const inputCountdown = new InputCountdown(
  () => model,
  () => activeGame && activeInput && !inputExpiryElapsed && !replaySession.playing && !projectSwitcherOpen
    ? runtimeInputCountdown(activeGame.runtime)
    : null,
  () => renderConsole(),
);
interface PendingMapInput {
  readonly runtime: RuntimeController;
  readonly generation: string;
  readonly releaseTimer: () => void;
  readonly cancelRead: () => void;
  readonly timeout: number;
}
let pendingMapInput: PendingMapInput | null = null;
const MAP_INPUT_TIMEOUT_MS = 30_000;
let extensionSources: readonly ExtensionSource[] = [];
let extensionManifests: readonly (ExtensionManifest & { automatic?: boolean })[] = [];
const installedSource = { kind: "library", name: "Installed extensions" } as const;
const rememberedSources = new WeakMap<FileProvider, RememberedSource>();
let chosenProject: ReopenedSource | null = null;
const zipButton = document.querySelector<HTMLButtonElement>("#select-zip")!;
const manageSaves = document.querySelector<HTMLButtonElement>("#manage-saves")!;
const launchSummary = document.querySelector<HTMLElement>("#launch-summary")!;
const recentSelections = createRecentSelectionUi({ project: selectRecentProject, extension: reopenExtension, launch: reopenLaunch });
let extensionPendingReselect = false;
const manageSelected = document.querySelector<HTMLButtonElement>("#manage-extensions");
const restartExtensions = document.querySelector<HTMLButtonElement>("#restart-extensions");
const installedExtensions = document.querySelector<HTMLButtonElement>("#installed-extensions");
const reviewExtensions = document.querySelector<HTMLInputElement>("#extension-review");
const lastReportButton = document.querySelector<HTMLButtonElement>("#last-extension-report");
let activeSummary: ExtensionSummary | null = null;
let lastSummary: ExtensionSummary | null = null;
let settingsReturnFocus: HTMLElement | null = null;
let desktopProjectMount: BreraDesktopDirectory | null = null;
let desktopActiveExtensionMounts: readonly BreraDesktopDirectory[] = [];
const desktopInFlightExtensionMounts = new Map<string, number>();
const desktopKnownMounts = new Map<string, BreraDesktopDirectory>();
const desktopMountGenerations = new WeakMap<BreraDesktopDirectory, number>();
const desktopProviderMounts = new WeakMap<FileProvider, BreraDesktopDirectory>();
const desktopPage = createDesktopPage(() => {
  desktopProjectMount = null;
  setChosenProject(null);
  desktopActiveExtensionMounts = [];
  extensionSources = [];
  extensionManifests = [];
  extensionPendingReselect = false;
  updateExtensionLabel();
  desktopInFlightExtensionMounts.clear();
  desktopKnownMounts.clear();
  setNotice("Desktop session expired; choose the project again.", true);
}, reportProjectSelectionError);
const TOGGLE_HOTKEYS = 0x2_0044;
let hotkeysEnabled = false;
let hotkeyQueue = Promise.resolve();
const keyNavigation = new KeyNavigation(document);
let reloadTimer: number | null = null;
let reloadBusy = false;
let reloadController: AbortController | null = null;
// Cancelling the watcher can clear reloadBusy before its VM rollback completes.
let reloadTransaction: { runtime: RuntimeController; epoch: number } | null = null;
let sourceReloadBusy = false;
let launchEpoch = 0;
let disposingRuntime: RuntimeController | null = null;
let projectSelection: ProjectSelectionLease | null = null;
let extensionSelection: SelectionOperation | null = null;
const cancelProjectButton = document.querySelector<HTMLButtonElement>("#cancel-project-selection");
const cancelExtensionButton = document.querySelector<HTMLButtonElement>("#cancel-extension-selection");
let projectSwitcherOpen = false;
let projectSwitcherPause: { runtime: RuntimeController; pause: RuntimeSelectionPause } | null = null;
let projectSwitcherResume: { runtime: RuntimeController } | null = null;
const keyboardMacros = document.querySelector<HTMLInputElement>("#setting-keyboard-macros");
const clickEmptyString = document.querySelector<HTMLInputElement>("#setting-click-empty-string");
type InputMacroWaiter = {
  readonly generation: string;
  readonly promise: Promise<Extract<VmEvent, { type: "needInput" }>>;
  readonly boundary: Promise<void>;
  resolve(event: Extract<VmEvent, { type: "needInput" }>): void;
  cancel(error: Error, settleBoundary?: boolean): void;
};

type InputMacroSession = {
  owner: RuntimeController;
  epoch: number;
  controller: AbortController;
  skipActive: boolean;
  submission: Promise<void> | null;
  waiter: InputMacroWaiter | null;
  clearAllowed: boolean;
  clearTask: Promise<void> | null;
  cancelTask: Promise<void> | null;
};
let inputMacro: InputMacroSession | null = null;
let useMouseEnabled = true;
let useKeyMacroEnabled = true;
let primitivePointerGesture: {
  source: PointerEvent;
  owner: RuntimeController;
  epoch: number;
  consumed: boolean;
} | null = null;
let pointerGestureCleanup: number | undefined;

function clearPointerGesture(): void {
  window.clearTimeout(pointerGestureCleanup);
  pointerGestureCleanup = undefined;
  primitivePointerGesture = null;
}

window.addEventListener("pointerdown", clearPointerGesture, true);
window.addEventListener("pointercancel", clearPointerGesture, true);
window.addEventListener("blur", clearPointerGesture);
window.addEventListener("pointerup", (event) => {
  const gesture = primitivePointerGesture;
  if (!gesture || gesture.source.pointerId !== event.pointerId || gesture.source.button !== event.button) return;
  pointerGestureCleanup = window.setTimeout(() => {
    if (primitivePointerGesture === gesture) clearPointerGesture();
  }, 0);
}, true);

function setInputPolicy(useMouse: boolean, useKeyMacro: boolean): void {
  useMouseEnabled = useMouse;
  useKeyMacroEnabled = useKeyMacro;
  if (keyboardMacros) {
    keyboardMacros.disabled = !useKeyMacro;
  }
  if (!useKeyMacro) cancelInputMacro();
}
let systemInputBusy = false;
interface RuntimeExit {
  owner: RuntimeController;
  epoch: number;
  restart: boolean;
  confirmed: boolean;
  started: boolean;
}
let runtimeExit: RuntimeExit | null = null;
let restartedWithoutInput = false;
const confirmRuntimeExit = document.querySelector<HTMLButtonElement>("#confirm-runtime-exit");
let projectScanController: AbortController | null = null;
let extensionEpoch = 0;
let inputCollapsed = false;
let loadingFinishFrame: number | null = null;
let loadingEpoch = 0;
let loadingRuntime: RuntimeController | null = null;
let persistentSourceRevision = 0;
let reloadBusyToken = 0;
let previewedLoadLabel: string | null = null;
const homeStatus = document.querySelector<HTMLElement>("#home-status")!;
const editorButton = document.querySelector<HTMLButtonElement>("#open-editor");
const timingReport = document.querySelector<HTMLElement>("#launch-timings");
const clearLocalSources = document.querySelector<HTMLButtonElement>("#clear-local-sources")!;
function showLaunchTiming(timing?: LaunchTiming, current?: string): void {
  if (!timingReport) return;
  const text = launchTimings?.checked ? timing?.report() : undefined;
  timingReport.hidden = !text;
  timingReport.textContent = text && current ? text + "\n" + current : text ?? "";
}

const loadReport = document.querySelector<HTMLElement>("#load-report");
let statusRevision = 0;
let reloadProgressStatusRevision: number | null = null;
let sourceProgressStatusRevision: number | null = null;
let sourceProgressBaselineRevision = 0;

const settingsController = createSettingsController(
  {
    quickMode,
    memoryOnly,
    debugMode,
    launchTimings,
    maxConsoleLines,
    maximizeConsoleHeight,
    showConsoleSize,
    rollingReplay,
    hotReloadSetting,
    hotReloadPoll,
    localResourcePoll,
    keyboardMacros,
    clickEmptyString,
  },
  {
    applyConsoleLimit,
    applyInputBarState,
    applyConsoleHeightMode,
    applyConsoleSizeVisibility,
    consoleLimit,
    getInputCollapsed: () => inputCollapsed,
    setInputCollapsed: (value) => {
      inputCollapsed = value;
    },
    storageStatus: (message) => {
      const element = document.querySelector<HTMLElement>("#settings-storage-status");
      if (element) {
        element.textContent = message;
        element.hidden = !message;
      }
    },
  },
);
applyConsoleLimit();
settingsController.disableUnavailable();
const consoleFontController = createConsoleFontController(() => {
  viewport?.sync(true);
  renderer?.invalidateImages();
  islandRenderer?.invalidateImages();
  renderConsole();
});
const settingsReady = Promise.all([settingsController.restore(), consoleFontController.ready]);
function quickUiSession(): QuickUiSession | null {
  const game = activeGame;
  if (!game?.quickStore) return null;
  return {
    runtime: game.runtime,
    store: game.quickStore,
    memoryOverlay: game.memoryOverlay,
    extensionScoped: game.extensionScoped,
    quickScope: game.quickScope,
    launchEpoch,
    runtimeEpoch: game.runtimeEpoch,
    replayFingerprint,
  };
}
function isCurrentQuickUiSession(session: QuickUiSession): boolean {
  const current = quickUiSession();
  return current?.runtime === session.runtime &&
    current.store === session.store &&
    current.memoryOverlay === session.memoryOverlay &&
    current.extensionScoped === session.extensionScoped &&
    current.quickScope === session.quickScope &&
    current.launchEpoch === session.launchEpoch &&
    current.runtimeEpoch === session.runtimeEpoch &&
    current.replayFingerprint === session.replayFingerprint;
}
const quickUi = createQuickUi({
  elements: { input, quickSave, quickLoad, quickMode, memoryOnly },
  getSession: quickUiSession,
  isCurrentSession: isCurrentQuickUiSession,
  isRuntimeOwner: isCurrentRuntime,
  isSelectionBlocked: () => runtimeExit !== null || inputMacro !== null || systemInputBusy || projectSwitcherOpen || projectSwitcherResuming() || projectSelection?.epoch === launchEpoch || reloadInProgress() || replaySession.busy,
  isLoading: () => app?.classList.contains("loading") === true,
  coordinateSourceOperation: coordinateSessionOperation,
  snapshotRuntimeForQuickSave,
  runtimeState,
  getConsoleSnapshot: () => model.snapshot(),
  getPrompt: () => ({
    value: input?.value ?? "",
    position: activeInput?.acceptInput ? activeTextBoxPosition : pendingTextBoxPosition,
  }),
  prepareConsoleRestore,
  rebindConsoleChoices,
  renderConsole,
  setStatus,
  setNotice,
  clearInputPresentation,
  updateInputAvailability,
  canFocusInput: () => !inputCollapsed && settingsPanel?.hidden !== false &&
    projectSelect?.hidden !== false && !app?.classList.contains("editor-open"),
  invalidateReplay: (statusText) => {
    invalidateActiveReplay();
    editor.resetReplayControls(statusText);
  },
  invalidateImages: () => {
    renderer?.invalidateImages();
    islandRenderer?.invalidateImages();
  },
  ensureRollingReplay,
});
createQuickShortcuts({
  save: quickSave,
  load: quickLoad,
  canRun: () => activeGame !== null && !projectSwitcherOpen && projectSelect?.hidden !== false &&
    settingsPanel?.hidden !== false && !app?.classList.contains("editor-open"),
});
if (globalThis.__BRERA_LAUNCHER__ === true && globalThis.__BRERA_DESKTOP_NONCE__ && globalThis.breraDesktopBeginPage) {
  const ready = globalThis.breraDesktopBeginPage(desktopPage.id, globalThis.__BRERA_DESKTOP_NONCE__);
  void ready.catch(() => undefined);
  const lock = globalThis.breraDesktopTryLockQuickSave;
  const memory = globalThis.breraDesktopGetMemoryUsage;
  const restart = globalThis.breraDesktopRestart;
  const quit = globalThis.breraDesktopQuit;
  const end = globalThis.breraDesktopEndPage;
  if (lock) globalThis.breraDesktopTryLockQuickSave = (...args) => ready.then(() => lock(...args));
  if (memory) globalThis.breraDesktopGetMemoryUsage = (...args) => ready.then(() => memory(...args));
  if (restart) globalThis.breraDesktopRestart = (...args) => ready.then(() => restart(...args));
  if (quit) globalThis.breraDesktopQuit = (...args) => ready.then(() => quit(...args));
  if (end) globalThis.breraDesktopEndPage = (...args) => ready.then(() => end(...args));
}
updateExtensionLabel();
const restartContext = consumeRestartContext();
restartedWithoutInput = !!restartContext;
if (globalThis.__BRERA_LAUNCHER__ === true) {
  configureLauncherMode();
  keepLauncherSession();
  if (restartContext === false) showLauncherRetry();
  else void (restartContext ? resumeRestart(restartContext) : startLauncher());
} else if (restartContext) {
  void resumeRestart(restartContext);
}

if (globalThis.__BRERA_DESKTOP__ === true) void desktopPage.ensure().catch(reportProjectSelectionError);

window.addEventListener("visibilitychange", refreshDesktopPageHeartbeat);
window.addEventListener("pageshow", resumeDesktopPage);
window.addEventListener("pagehide", endDesktopPage);

function endDesktopPage(event: PageTransitionEvent): void {
  if (globalThis.__BRERA_DESKTOP__ !== true && !(globalThis.__BRERA_LAUNCHER__ === true && globalThis.breraDesktopEndPage)) return;
  desktopPage.stop();
  if (event.persisted) return;
  void flushSettingsWrites().catch(() => undefined);
  window.removeEventListener("visibilitychange", refreshDesktopPageHeartbeat);
  window.removeEventListener("pageshow", resumeDesktopPage);
  window.removeEventListener("pagehide", endDesktopPage);
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const release = globalThis.breraDesktopReleaseMount;
  if (!nonce) return;
  if (release) {
    for (const mount of desktopKnownMounts.values()) {
      void release(mount.mountId, nonce).catch(() => undefined);
    }
  }
  const end = globalThis.breraDesktopEndPage;
  if (end) void end(desktopPage.id, nonce).catch(() => undefined);
}

function resumeDesktopPage(event: PageTransitionEvent): void {
  if (globalThis.__BRERA_DESKTOP__ !== true) {
    if (event.persisted && globalThis.__BRERA_LAUNCHER__ === true && globalThis.breraDesktopBeginPage) location.reload();
    return;
  }
  desktopPage.queue();
  if (event.persisted) location.reload();
}

function refreshDesktopPageHeartbeat(): void {
  if (document.visibilityState === "visible") desktopPage.queue();
}

consoleElement?.addEventListener("scroll", () => {
  if (!consoleElement) return;
  const atBottom =
    consoleElement.scrollHeight -
      consoleElement.scrollTop -
      consoleElement.clientHeight <=
    1;
  applyTextBoxPosition(atBottom ? activeTextBoxPosition : null);
});

toolbarSelect?.addEventListener("click", () => {
  if (toolbarSelect?.disabled) return;
  if (projectSwitcherOpen) leaveProjectPicker();
  else setProjectSwitcherOpen(true);
});

cancelProjectButton?.addEventListener("click", () => {
  void cancelProjectSelection().catch(reportProjectSelectionError);
});
cancelExtensionButton?.addEventListener("click", () => {
  extensionSelection?.cancel();
  extensionSelection = null;
  ++extensionEpoch;
  if (projectSwitcherOpen) resetHomeStatus();
  else setStatus(activeInput ? "Waiting input" : currentRuntime() ? "Stopped" : "Select a project to start.");
  updateInputAvailability();
});

projectSelect?.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.isComposing) return;
  if (urlPanel && !urlPanel.hidden) {
    showProjectUrl(false);
    urlMode?.focus();
  } else if (projectSwitcherOpen && !toolbarSelect?.disabled) {
    leaveProjectPicker();
    toolbarSelect?.focus();
  } else return;
  event.preventDefault();
  event.stopPropagation();
});

function leaveProjectPicker(): void {
  const previous = chosenProject;
  setChosenProject(null);
  setProjectSwitcherOpen(false);
  void discardReopenedSource(previous).catch(reportProjectSelectionError);
}

function setProjectSwitcherOpen(open: boolean): void {
  if (open) {
    cancelInputMacro();
    const runtime = currentRuntime();
    if (runtime && projectSwitcherPause?.runtime !== runtime) {
      const pause = pauseRuntimeForSelection(runtime);
      releaseProjectSwitcherPause();
      projectSwitcherPause = { runtime, pause };
      inputCountdown.capture();
      inputCountdown.dispose();
      clearInputExpiryTimer();
    }
  } else {
    releaseProjectSwitcherPause();
  }
  projectSwitcherOpen = open;
  updateExtensionLabel();
  app?.classList.toggle("project-switch-open", open);
  toolbarSelect?.setAttribute("aria-expanded", String(open));
  if (toolbarSelect) toolbarSelect.textContent = open ? "Back to game" : "Home";
  if (projectSelect) projectSelect.hidden = !open && activeGame !== null;
  if (open) {
    resetHomeStatus();
    editor.close();
    setSettingsOpen(false);
    select?.focus();
  } else {
    showProjectUrl(false);
    positionConsoleSize();
  }
  editor.setInteractionBlocked(open || projectSelection?.epoch === launchEpoch);
  quickUi.updateButtons();
  updateInputAvailability();
  if (!open) scheduleHotReloadCheck();
}

function releaseProjectSwitcherPause(): void {
  const held = projectSwitcherPause;
  if (!held) return;
  projectSwitcherPause = null;
  const resuming = { runtime: held.runtime };
  projectSwitcherResume = resuming;
  void held.pause.resume().catch((error: unknown) => {
    if (currentRuntime() === held.runtime) reportProjectSelectionError(error);
  }).finally(() => {
    if (projectSwitcherResume !== resuming) return;
    projectSwitcherResume = null;
    if (currentRuntime() !== held.runtime || projectSwitcherOpen) return;
    inputCountdown.capture();
    inputCountdown.schedule();
    if (!inputExpiryElapsed && activeInput) {
      scheduleInputExpiry(held.runtime, activeInput, true);
    }
    updateInputAvailability();
  });
}

function projectSwitcherResuming(): boolean {
  return projectSwitcherResume !== null && projectSwitcherResume.runtime === currentRuntime();
}

function setChosenProject(source: ReopenedSource | null): void {
  chosenProject = source;
  selectedProject.replaceChildren();
  if (!source) {
    selectedProject.textContent = "No project selected.";
    launchSummary.textContent = "Choose a project to start.";
    startProject.disabled = true;
    return;
  }
  const remembered = rememberedSources.get(source.provider);
  const name = document.createElement("strong");
  name.textContent = source.mount?.name || remembered?.name || projectFolderName(source.provider);
  const detail = document.createElement("small");
  detail.textContent = remembered?.kind === "zip" ? "ZIP game" : remembered?.kind === "url" ? sourceLabel(remembered)! : "Local folder";
  selectedProject.append(name, detail);
  launchSummary.replaceChildren(name.cloneNode(true), document.createElement("small"));
  showProjectUrl(false);
}

async function chooseProject(open: (operation: ProjectSelectionLease) => Promise<ReopenedSource | null>): Promise<void> {
  restartedWithoutInput = false;
  const epoch = beginProjectSelection(true);
  const operation = projectOperation(epoch);
  let source: ReopenedSource | null = null;
  try {
    source = await open(operation);
    operation.signal.throwIfAborted();
    if (!source) return;
    const previous = chosenProject;
    setChosenProject(source);
    updateExtensionLabel();
    setPickerStatus("Ready to start.");
    await discardReopenedSource(previous);
  } catch (error) {
    if (epoch === launchEpoch) reportProjectSelectionError(error);
  } finally {
    if (epoch === launchEpoch) {
      if (loadingEpoch === epoch) setProjectLoading(false, epoch);
      if (activeGame && !chosenProject) setProjectSwitcherOpen(false);
      await finishProjectSelection(epoch);
    }
    if (source !== chosenProject) await discardReopenedSource(source).catch(reportProjectSelectionError);
  }
}

select?.addEventListener("click", () => {
  if (globalThis.__BRERA_LAUNCHER__ === true) {
    void startLauncher();
    return;
  }
  void chooseProject(async operation => {
    if (globalThis.__BRERA_DESKTOP__ === true) return selectDesktopProject(operation);
    if (!window.showDirectoryPicker) throw new Error("File System Access API is unavailable");
    let root = await window.showDirectoryPicker({ mode: "readwrite", id: "brera-project" });
    let provider = new LocalFileProvider(root);
    const path = await selectGamePath(provider, operation);
    if (path) {
      for (const name of path.split("/")) root = await operation.wait(root.getDirectoryHandle(name));
      provider = new LocalFileProvider(root);
    }
    rememberProvider(provider, { kind: "local", name: root.name, handle: root });
    return { provider, mount: null };
  });
});

const showZipLibrary = bindZipLibrary({
  select: game => selectRecentProject({ kind: "zip", id: game.id, name: zipGameName(game) }),
  async remove(id) {
    if (chosenProject?.provider.identity === `zip:${id}`) {
      setChosenProject(null);
      resetHomeStatus();
      updateExtensionLabel();
    }
    await recentSelections.history.forgetZip(id);
  },
});
zipButton.addEventListener("click", showZipLibrary);

manageSaves.addEventListener("click", () => {
  if (activeGame?.visible() && !manageSaves.disabled) {
    openSaveManager(activeGame, memoryOnly?.checked ?? false, quickUi);
  }
});

startProject.addEventListener("click", async () => {
  const source = chosenProject;
  if (!source || startProject.disabled) return;
  const epoch = beginProjectSelection();
  setStatus("Preparing project");
  try {
    await replaceProjectProvider(source.provider, source.mount, epoch);
  } catch (error) {
    if (epoch === launchEpoch) reportProjectSelectionError(error);
  } finally {
    await finishProjectSelection(epoch);
  }
});

async function selectGamePath(provider: FileProvider, operation: ProjectSelectionLease): Promise<string> {
  operation.signal.throwIfAborted();
  setProjectLoading(true, operation.epoch);
  setPickerStatus("Scanning project (looking for games)");
  const games = await findGames(provider, operation.signal);
  operation.signal.throwIfAborted();
  if (games.length < 2) return games[0] ?? "";
  setPickerStatus("Select a game to run.");
  return chooseGame(games, operation.signal);
}

urlForm?.addEventListener("submit", (event) => {
  event.preventDefault();
  if (!sourceUrl?.value) return;
  const url = sourceUrl.value;
  void chooseProject(async operation => {
    setProjectLoading(true, operation.epoch);
    setPickerStatus("Detecting source");
    const provider = await createUrlProvider(url, undefined, operation.signal);
    rememberUrlProvider(provider, url);
    return { provider, mount: null };
  });
});

function showProjectUrl(show: boolean): void {
  if (urlPanel) urlPanel.hidden = !show;
  urlMode?.setAttribute("aria-expanded", String(show));
  if (show) sourceUrl?.focus();
}

urlMode?.addEventListener("click", () => showProjectUrl(!!urlPanel?.hidden));

bindExtensionPanel({
  open() {
    editor.close();
    setSettingsOpen(false);
    setExtensionPanelOpen(true);
  },
  edit(id) { void editExtensionSelection(false, id); },
  addUrl(url) { void setUrlExtension(url); },
});
restartExtensions?.addEventListener("click", async () => {
  if (!activeGame?.source || !extensionPendingReselect || restartExtensions.disabled) return;
  if (!confirm("Restart this game with the selected extensions? Unsaved progress will be lost.")) return;
  try { await restartSelectedProject(); }
  catch (error) { reportProjectSelectionError(error); }
});

manageSelected?.addEventListener("click", () => void editExtensionSelection(false));
installedExtensions?.addEventListener("click", () => void editExtensionSelection(true));
lastReportButton?.addEventListener("click", () => {
  if (lastSummary) void showExtensionReport(lastSummary);
});

selectExtension?.addEventListener("click", () => {
  void selectLocalExtension();
});

clearExtension?.addEventListener("click", () => {
  void clearLoadedExtension();
});

quickSave?.addEventListener("click", () => {
  const pending = quickUi.save();
  editor.resetReplayControls();
  void pending.finally(() => editor.resetReplayControls());
});

quickLoad?.addEventListener("click", () => {
  const pending = quickUi.load();
  editor.resetReplayControls();
  void pending.finally(() => editor.resetReplayControls());
});

copyConsole?.addEventListener("click", () => {
  const activeRuntime = currentRuntime();
  const epoch = currentRuntimeEpoch();
  const generation = modelGeneration;
  const current = () =>
    activeRuntime !== null &&
    isCurrentRuntime(activeRuntime, epoch) &&
    projectSelection?.epoch !== launchEpoch &&
    modelGeneration === generation;
  void navigator.clipboard
    .writeText(model.displayLogText())
    .then(() => {
      if (current()) setStatus("Console copied");
    })
    .catch((error: unknown) => {
      if (current())
        setStatus(
          `Copy failed: ${error instanceof Error ? error.message : String(error)}`,
        );
    });
});

openSettings?.addEventListener("click", () => {
  setSettingsOpen(settingsPanel?.hidden !== false);
});

function setSettingsOpen(open: boolean): void {
  const wasOpen = settingsPanel?.hidden === false;
  if (open) {
    if (!wasOpen) {
      const active = document.activeElement;
      settingsReturnFocus = app?.classList.contains("editor-open") && editorButton
        ? editorButton
        : active instanceof HTMLElement && active !== document.body && !settingsPanel?.contains(active)
          ? active
          : openSettings;
    }
    editor.close();
    positionSettingsPanel();
  }
  if (settingsPanel) settingsPanel.hidden = !open;
  openSettings?.setAttribute("aria-expanded", String(open));
  openSettings?.classList.toggle("active", open);
  if (open && !wasOpen) {
    const panel = settingsPanel;
    queueMicrotask(() => {
      if (!panel || panel.hidden) return;
      panel.querySelector<HTMLElement>(
        "input:not([disabled]), select:not([disabled]), button:not([disabled]), textarea:not([disabled])",
      )?.focus();
    });
  }
  if (!open && wasOpen) {
    const target = settingsReturnFocus;
    const fallback = openSettings;
    settingsReturnFocus = null;
    if (target?.isConnected && !target.hidden && !target.hasAttribute("disabled")) {
      queueMicrotask(() => target.focus());
    } else if (fallback && !fallback.hidden && !fallback.disabled) {
      queueMicrotask(() => fallback.focus());
    }
  }
}

function positionSettingsPanel(): void {
  if (!toolbar || !settingsPanel) return;
  settingsPanel.style.setProperty(
    "--settings-top",
    `${Math.ceil(toolbar.getBoundingClientRect().bottom) + 8}px`,
  );
}

settingsForm?.addEventListener("change", (event) => {
  if (event.target === launchTimings) showLaunchTiming();
  if (event.target === maximizeConsoleHeight) resetConsoleDimensions();
  applyConsoleHeightMode();
  applyConsoleSizeVisibility();
  void settingsController.persist();
  applyConsoleLimit();
  renderConsole();
  if (!rollingReplay?.checked) {
    invalidateRollingPreparation();
    rollingReplayRecorder.cancel();
  }
  else if (activeGame) void ensureRollingReplay(activeGame.runtime);
  updateHotReloadWatch();
});

resetConsoleSize?.addEventListener("click", resetConsoleDimensions);
clearLocalSources.addEventListener("click", async () => {
  clearLocalSources.disabled = true;
  try {
    await LocalSourceCache.clear();
    clearLocalSources.textContent = "Cleared";
  } catch {
    clearLocalSources.textContent = "Failed";
  } finally {
    clearLocalSources.disabled = false;
  }
});

hotReloadToggle?.addEventListener("click", () => {
  if (!hotReloadSetting) return;
  hotReloadSetting.checked = !hotReloadSetting.checked;
  void settingsController.persist();
  updateHotReloadWatch();
});

inputForm?.addEventListener("submit", (event) => {
  event.preventDefault();
  const activeRuntime = currentRuntime();
  if (!activeRuntime || !input || inputInteractionBlocked()) return;
  const value = input.value;
  void submitTypedInput(value);
});

input?.addEventListener("keydown", (event) => {
  if (event.defaultPrevented || event.isComposing || !event.ctrlKey || event.altKey || event.metaKey ||
      event.shiftKey || event.key.toLowerCase() !== "d" || activeInput?.kind === "primitiveMouseKey") return;
  if (handleHotkeyInput(TOGGLE_HOTKEYS, event)) event.preventDefault();
});

input?.addEventListener("paste", (event) => {
  if (!input || !useKeyMacroEnabled || !keyboardMacros?.checked || singleValueInput() || inputInteractionBlocked()) return;
  const text = event.clipboardData?.getData("text/plain");
  if (!text || !/[\r\n]/.test(text)) return;
  event.preventDefault();
  input.setRangeText(text.replace(/\r\n?|\n/g, "\\n"), input.selectionStart ?? 0, input.selectionEnd ?? 0, "end");
});

document.addEventListener("keydown", (event) => {
  if (event.target instanceof Element && event.target.closest(".extension-dialog, #extension-panel")) return;
  if (event.key === "Escape") {
    if (event.isComposing) return;
    if (settingsPanel?.hidden === false) {
      event.preventDefault();
      event.stopImmediatePropagation();
      setSettingsOpen(false);
      return;
    }
    if (app?.classList.contains("editor-open")) {
      if (event.target instanceof Element && event.target.closest("#editor-panel .cm-editor")) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      editor.close();
      return;
    }
    if (pendingMapInput) {
      event.preventDefault();
      event.stopImmediatePropagation();
      cancelPendingMapInput();
      updateInputAvailability();
      setNotice("Image map input cancelled");
      return;
    }
  }
  if (runtimeExit && !runtimeExit.confirmed && !runtimeExit.started &&
      event.key === "Enter" && !event.repeat && !event.isComposing &&
      !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey &&
      settingsPanel?.hidden !== false && !app?.classList.contains("editor-open")) {
    event.preventDefault();
    event.stopImmediatePropagation();
    runtimeExit.confirmed = true;
    void performRuntimeExit(runtimeExit);
    return;
  }
  if (event.key !== "Escape" || !inputMacro) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  cancelInputMacro();
  setNotice("Input macro cancelled");
}, true);

confirmRuntimeExit?.addEventListener("click", () => {
  if (!runtimeExit || runtimeExit.started) return;
  runtimeExit.confirmed = true;
  void performRuntimeExit(runtimeExit);
});

inputToggle?.addEventListener("click", () => {
  inputCollapsed = !inputCollapsed;
  applyInputBarState();
  void settingsController.persist();
});

keyboardMacros?.addEventListener("change", () => {
  if (!useKeyMacroEnabled || !keyboardMacros?.checked) cancelInputMacro();
});

function onEvent(
  event: VmEvent,
  eventRuntime: RuntimeController,
  eventEpoch: number,
): void {
  editor.handleEvent(event);
  const timedOutInput = activeInput &&
    isCurrentRuntime(eventRuntime, eventEpoch) &&
    runtimeState(eventRuntime) !== "waitingInput"
    ? activeInput
    : null;
  if (timedOutInput) {
    recordReplayTimeout(timedOutInput);
    clearInputPresentation();
  }
  replaySession.playback?.progress(event);
  if (event.type === "yield") {
    executionProgress += 1;
    if (status) status.dataset.executionProgress = String(executionProgress);
    finishProjectLoading(eventRuntime, eventEpoch);
    return;
  }
  if (event.type === "outputBatch") {
    const ops = consumePreviewedLoadLabel(debug.apply(event.ops));
    if (model.apply(ops, renderConsole, (enabled, checkpoint) => activeGame?.adapter.setRedraw(enabled, checkpoint)) && model.redrawEnabled) scheduleConsoleRender();
    if (model.redrawEnabled) applySurfaceBackground();
    finishProjectLoading(eventRuntime, eventEpoch);
    return;
  }
  if (event.type === "debugPause") {
    cancelInputMacro({ waitForBoundary: false });
    setStatus(`Paused: ${event.function} @ ${event.span.line}`);
    finishReplayStep(event);
    finishProjectLoading(eventRuntime, eventEpoch);
    return;
  }
  if (event.type === "needInput") {
    recordReplayTimeout(activeInput);
    cancelPendingMapInput();
    activeInput = event;
    scheduleInputExpiry(eventRuntime, event);
    if (event.kind === "enterKey" || event.kind === "anyKey") model.suspendChoices();
    else model.activateChoices(event.generation, event.acceptButtons, choiceInputContext(event));
    renderer?.setAnimationInterval(event.animationIntervalMs);
    islandRenderer?.setAnimationInterval(event.animationIntervalMs);
    activeGame?.adapter.clientBackground?.setInputWait(true, event.animationIntervalMs);
    renderConsole();
    inputState?.refreshPointer();
    activeGame?.adapter.setRedraw(model.redrawEnabled, true);
    setStatus("Waiting input");
    if (status) {
      status.dataset.inputGeneration = String(event.generation);
      status.dataset.inputAccepted = String(event.acceptInput);
      status.dataset.inputKind = event.kind;
      status.dataset.inputTimeoutMs = event.timeoutMs === null ? "" : String(event.timeoutMs);
    }
    updateInputAvailability();
    if (event.acceptInput) {
      const submitted = submittedTextBoxPosition;
      activeTextBoxPosition = pendingTextBoxPosition ?? (submitted?.runtime === eventRuntime && submitted.generation === event.generation ? submitted.position : null);
      pendingTextBoxPosition = null;
      applyTextBoxPosition(activeTextBoxPosition);
      if (!inputCollapsed && shouldFocusCommandInput()) input?.focus();
    }
    submittedTextBoxPosition = null;
    if (activeGame) {
      const activeRuntime = activeGame.runtime;
      if (replayRecorder.recording || rollingReplayRecorder.recording) {
        const boundary = createReplayBoundary(
          () => model.snapshot(),
          () => model.logText(),
          (signal) => snapshotRuntime(activeRuntime, signal),
        );
        const release = holdRuntimeInputTimer(activeRuntime);
        try {
          const handle = runtimeReplaySharedMemoryNextHandle(activeRuntime);
          for (const recorder of [replayRecorder, rollingReplayRecorder]) {
            recorder.checkpoint(event.generation, event.kind, boundary.console, boundary.runtime, boundary.consoleState, handle, boundary.digests, captureReplayPrompt());
          }
          const boundaryDone = rollingReplayRecorder.checkingResources
            ? replayRecorder.settleBoundary()
            : settleReplayBoundary();
          void boundaryDone.then(release, release);
        } catch (error) {
          release();
          throw error;
        }
      }
      void ensureRollingReplay(activeRuntime, eventEpoch).catch(() => {
        if (isCurrentRuntime(activeRuntime, eventEpoch)) rollingReplayRecorder.cancel();
      });
    }
    const macro = inputMacro;
    if (macro?.waiter && macro.owner === eventRuntime && macro.epoch === eventEpoch) {
      const waiter = macro.waiter;
      macro.waiter = null;
      waiter.resolve(event);
    }
    replaySession.playback?.resolve(event);
    finishProjectLoading(eventRuntime, eventEpoch);
    return;
  }
  if (event.type === "quit") {
    cancelInputMacro({ waitForBoundary: false });
    inputCountdown.dispose();
    replayRecorder.cancel();
    rollingReplayRecorder.cancel();
    clearInputPresentation();
    finishProjectLoading(eventRuntime, eventEpoch);
    if (replaySession.playing) {
      setStatus("Replay stopped at game exit");
      return;
    }
    runtimeExit = {
      owner: eventRuntime, epoch: eventEpoch, restart: event.restart,
      confirmed: !event.confirm && !(event.restart && restartedWithoutInput), started: false,
    };
    setStatus(runtimeExit.confirmed ? "Closing game..." : event.restart
      ? "Press Enter or click Restart to restart the game"
      : "Press Enter or click Exit to close the game");
    quickUi.updateButtons();
    updateInputAvailability();
    void performRuntimeExit(runtimeExit);
    return;
  }
  if (event.type === "halt") {
    cancelInputMacro({ waitForBoundary: false });
    finishReplayStep(event);
    clearInputExpiryTimer();
    activeInput = null;
    model.deactivateChoices();
    renderer?.setAnimationInterval(null);
    islandRenderer?.setAnimationInterval(null);
    renderConsole();
    activeTextBoxPosition = null;
    applyTextBoxPosition(null);
    setStatus("Stopped");
    updateInputAvailability();
    finishProjectLoading(eventRuntime, eventEpoch);
  }
  if (event.type === "fault") {
    cancelInputMacro({ waitForBoundary: false });
    finishReplayStep(event);
    clearInputPresentation();
    setStatus(`${event.fault.code}: ${event.fault.message}`);
    if (status) {
      const detail = JSON.stringify(event.fault, (_key, value: unknown) =>
        typeof value === "bigint" ? value.toString() : value);
      status.dataset.fault = detail;
      status.title = faultSummary(event.fault);
    }
    updateInputAvailability();
    quickUi.updateButtons();
    finishProjectLoading(eventRuntime, eventEpoch);
  }
}

function consumePreviewedLoadLabel(ops: readonly OutputOp[]): readonly OutputOp[] {
  if (previewedLoadLabel === null) return ops;
  const index = ops.findIndex(
    (op) => op.op === "singleLine" && op.text === previewedLoadLabel,
  );
  if (index < 0) return ops;
  previewedLoadLabel = null;
  return [...ops.slice(0, index), ...ops.slice(index + 1)];
}

function finishReplayStep(event: Extract<VmEvent, { type: "debugPause" | "halt" | "fault" }>): void {
  recordReplayTimeout(activeInput);
  if (activeGame && (replayRecorder.recording || rollingReplayRecorder.recording)) {
    const activeRuntime = activeGame.runtime;
    const boundary = createReplayBoundary(
      () => model.snapshot(),
      () => model.logText(),
      (signal) => snapshotRuntime(activeRuntime, signal),
    );
    const handle = runtimeReplaySharedMemoryNextHandle(activeRuntime);
    for (const recorder of [replayRecorder, rollingReplayRecorder]) {
      recorder.terminal(event, boundary.console, boundary.runtime, boundary.consoleState, handle, boundary.digests, captureReplayPrompt());
    }
    void settleReplayBoundary();
  }
  replaySession.playback?.resolve(event);
}

function faultSummary(fault: RuntimeFault): string {
  const at = `${fault.function ?? "<top>"} @ ${fault.span.source}:${fault.span.line}:${fault.span.column}`;
  const variable = fault.variable === null
    ? ""
    : `\n${fault.variable}:${fault.indices.map(String).join(":")}`;
  const frames = fault.frames.map(([name, span]) =>
    `${name} @ ${span.source}:${span.line}:${span.column}`).join("\n");
  return `${fault.code}: ${fault.message}\n${at}${variable}${frames ? `\n${frames}` : ""}`;
}

function submitPrimitiveEvent(event: PrimitiveInput, source?: PointerEvent): void {
  const activeRuntime = currentRuntime();
  if ((!useMouseEnabled && event.eventType !== 3) || !activeRuntime || inputInteractionBlocked()) return;
  if (event.eventType === 1 && activeInput?.kind === "enterKey" && !activeInput.acceptInput) return;
  const epoch = currentRuntimeEpoch();
  const gesture = source ? { source, owner: activeRuntime, epoch, consumed: false } : null;
  if (gesture) primitivePointerGesture = gesture;
  restartedWithoutInput = false;
  void submitPrimitiveInput(activeRuntime, event, () => {
    const inputEvent = activeInput;
    if (!inputEvent) return false;
    return prepareReplayInput(
      activeRuntime,
      epoch,
      inputEvent,
      { type: "primitive", value: event },
      () => activeInput?.kind === "primitiveMouseKey",
    ).then((accepted) => {
      if (accepted && gesture && primitivePointerGesture === gesture) gesture.consumed = true;
      return accepted;
    });
  }).catch((error: unknown) =>
    handleInputError(error, activeRuntime, epoch),
  );
}

function handleHotkeyInput(keyData: number, event: KeyboardEvent): boolean {
  const activeRuntime = currentRuntime();
  if (!activeRuntime || inputInteractionBlocked()) return replaySession.blocksInput || replaySession.importing;
  if (activeInput?.kind === "primitiveMouseKey") return true;
  if (!useKeyMacroEnabled) return false;
  if (keyData === TOGGLE_HOTKEYS) {
    if (event.repeat) return true;
    if (!hotkeyAvailable(activeRuntime)) {
      setStatus("HOTKEY.ERB is unavailable");
      return true;
    }
    hotkeysEnabled = !hotkeysEnabled;
    setStatus(`Hotkeys ${hotkeysEnabled ? "on" : "off"}`);
    return true;
  }
  if (!hotkeysEnabled || runtimeState(activeRuntime) !== "waitingInput") return false;
  if (event.ctrlKey && !event.altKey && !event.metaKey && event.key.toLowerCase() === "c" && window.getSelection()?.toString()) return false;
  const epoch = currentRuntimeEpoch();
  const inputEvent = activeInput;
  const fallback = captureKey(event);
  const navigation = keyNavigation.capture(event);
  const draft = input?.value;
  const draftRevision = textBoxRevision;
  hotkeyQueue = hotkeyQueue
    .then(async () => {
      const current = () => !inputInteractionBlocked();
      if (!inputEvent || !replayInputCurrent(activeRuntime, epoch, inputEvent, current)) return;
      const handled = await submitHotkeyInput(activeRuntime, keyData, async () => {
        if (!await prepareReplayInput(activeRuntime, epoch, inputEvent, { type: "hotkey", value: keyData }, current)) return false;
        restartedWithoutInput = false;
        if (input && input.value === draft && textBoxRevision === draftRevision) input.value = "";
        return true;
      });
      if (!handled &&
        isCurrentRuntime(activeRuntime, epoch) &&
        activeInput === inputEvent &&
        !inputInteractionBlocked()
      ) {
        if (!navigation?.()) replayKey(fallback);
      }
    })
    .catch((error: unknown) => handleInputError(error, activeRuntime, epoch));
  return true;
}

interface CapturedKey {
  key: string;
  shift: boolean;
  control: boolean;
  alt: boolean;
  meta: boolean;
  target: EventTarget | null;
}

function captureKey(event: KeyboardEvent): CapturedKey {
  return {
    key: event.key,
    shift: event.shiftKey,
    control: event.ctrlKey,
    alt: event.altKey,
    meta: event.metaKey,
    target: event.target,
  };
}

function replayKey(event: CapturedKey): void {
  if (event.target instanceof Element) {
    const choice = event.target.closest<HTMLButtonElement>("button.console-choice");
    if (choice) {
      if ((event.key === "Enter" || event.key === " ") && !event.control && !event.alt && !event.meta && choice.isConnected && !choice.disabled) choice.click();
      return;
    }
  }
  if (!input || input.disabled) return;
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? start;
  if (event.key.length === 1 && !event.control && !event.alt && !event.meta) {
    input.setRangeText(event.key, start, end, "end");
    return;
  }
  if (event.key === "Enter") {
    inputForm?.requestSubmit();
    return;
  }
  if (event.key === "Backspace") {
    input.setRangeText(
      "",
      start === end ? Math.max(0, start - 1) : start,
      end,
      "end",
    );
    return;
  }
  if (event.key === "Delete") {
    input.setRangeText(
      "",
      start,
      start === end ? Math.min(input.value.length, end + 1) : end,
      "end",
    );
    return;
  }
  if (event.key === "Home" || event.key === "End") {
    const position = event.key === "Home" ? 0 : input.value.length;
    input.setSelectionRange(event.shift ? start : position, position);
    return;
  }
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    const direction = event.key === "ArrowLeft" ? -1 : 1;
    const position = Math.max(
      0,
      Math.min(input.value.length, (direction < 0 ? start : end) + direction),
    );
    input.setSelectionRange(event.shift ? start : position, position);
  }
}

function resetHomeStatus(): void {
  homeStatus.textContent = chosenProject ? "Ready to start." : "Select a project to start.";
}

function setPickerStatus(text: string): void {
  if (projectSwitcherOpen) homeStatus.textContent = text;
  else setStatus(text);
}

function setStatus(text: string | readonly string[]): void {
  statusRevision += 1;
  setLoadReport(null);
  if (!status) return;
  if (typeof text === "string") {
    delete status.dataset.scanProgress;
    status.textContent = text;
  } else {
    if (status.children.length !== text.length) {
      status.replaceChildren(...text.flatMap(() => [document.createElement("span"), " "]));
    }
    for (const [index, field] of text.entries()) {
      const cell = status.children[index]!;
      if (cell.textContent !== field) cell.textContent = field;
    }
  }
  delete status.dataset.fault;
  delete status.dataset.notice;
  status.removeAttribute("title");
}

function setLoadReport(report: RuntimeLoadReport | null): void {
  if (!loadReport) return;
  const text = report ? formatLoadReport(report) : "";
  loadReport.textContent = text;
  const details = report ? formatLoadReportDetails(report) : "";
  loadReport.title = details;
  if (report) loadReport.setAttribute("aria-label", details);
  else loadReport.removeAttribute("aria-label");
  loadReport.hidden = report === null;
}

function setNotice(text: string, keepStatus = false): void {
  if (!keepStatus) setStatus(activeInput ? "Waiting input" : text);
  if (!status) return;
  status.dataset.notice = text;
  status.title = text;
}

function submitConsoleChoice(value: string, echo = false): void {
  const activeRuntime = currentRuntime();
  if (!activeRuntime || inputInteractionBlocked()) return;
  if (!activeInput || runtimeState(activeRuntime) !== "waitingInput") {
    if (activeInput) {
      recordReplayTimeout(activeInput);
      clearInputPresentation();
    }
    return;
  }
  const epoch = currentRuntimeEpoch();
  const inputEvent = activeInput;
  const draft = input?.value;
  const draftRevision = textBoxRevision;
  const replayInput = {
    type: "value",
    value,
    ...(echo ? { echo: true } : {}),
  } as const;
  void activeRuntime.submitInput(value, echo, {
    beforeSubmit: async () => {
      if (!inputEvent) return false;
      const accepted = await prepareReplayInput(activeRuntime, epoch, inputEvent, replayInput);
      if (accepted) {
        beginValueSubmission(draft, draftRevision);
      }
      return accepted;
    },
  }).catch((error: unknown) =>
    handleInputError(error, activeRuntime, epoch),
  );
}

function singleValueInput(): boolean {
  return Boolean(activeInput?.one && (activeInput.kind === "integer" || activeInput.kind === "string"));
}

async function submitTypedInput(value: string): Promise<void> {
  const activeRuntime = currentRuntime();
  if (!activeRuntime || !activeInput || inputInteractionBlocked()) return;
  const draftRevision = textBoxRevision;
  if (runtimeState(activeRuntime) !== "waitingInput") {
    recordReplayTimeout(activeInput);
    clearInputPresentation();
    return;
  }
  if (!singleValueInput() && value.length > 1 && value.startsWith("@")) {
    if (input && input.value === value) input.value = "";
    await submitSystemCommand(value);
    return;
  }
  let steps: InputMacroStep[];
  try {
    steps = useKeyMacroEnabled && keyboardMacros?.checked && !singleValueInput()
      ? parseInputMacroSteps(value)
      : [{ value, messageSkip: false }];
  } catch (error) {
    setNotice(error instanceof Error ? error.message : String(error));
    return;
  }
  if (steps.length === 1 && !steps[0]!.messageSkip) {
    submitConsoleChoice(steps[0]!.value, true);
    return;
  }
  const macro: InputMacroSession = {
    owner: activeRuntime,
    epoch: currentRuntimeEpoch(),
    controller: new AbortController(),
    skipActive: false,
    submission: null,
    waiter: null,
    clearAllowed: true,
    clearTask: null,
    cancelTask: null,
  };
  inputMacro = macro;
  quickUi.updateButtons();
  updateInputAvailability();
  try {
    const result = await runInputMacroSteps(
      steps,
      () => isCurrentRuntime(macro.owner, macro.epoch) ? activeInput : null,
      async (step, messageSkip) => {
        if (
          inputMacro !== macro ||
          macro.controller.signal.aborted ||
          !isCurrentRuntime(macro.owner, macro.epoch)
        ) {
          throw macro.controller.signal.reason ?? new DOMException("Input macro was cancelled", "AbortError");
        }
        if (messageSkip) macro.skipActive = true;
        const replayInput = {
          type: "value",
          value: step,
          echo: true,
          ...(messageSkip ? { messageSkip: true } : {}),
        } as const;
        const inputEvent = activeInput;
        if (!inputEvent) throw new Error("input macro lost its active input");
        const waiter = createInputMacroWaiter(macro, String(inputEvent.generation));
        const submission = macro.owner.submitInput(step, true, {
          messageSkip,
          beforeSubmit: async () => {
            const accepted = await prepareReplayInput(
              macro.owner,
              macro.epoch,
              inputEvent,
              replayInput,
              () => inputMacro === macro && !macro.controller.signal.aborted,
              () => input?.value === value && textBoxRevision === draftRevision,
            );
            if (!accepted) {
              throw macro.controller.signal.reason ??
                new DOMException("Input macro was cancelled", "AbortError");
            }
            beginValueSubmission(value, draftRevision);
            return true;
          },
        });
        macro.submission = submission;
        let submitted = false;
        try {
          await submission;
          submitted = true;
          const next = await waiter.promise;
          if (
            String(next.generation) === String(inputEvent.generation) ||
            !isCurrentRuntime(macro.owner, macro.epoch)
          ) {
            throw new Error("input macro did not reach a new input wait");
          }
        } catch (error) {
          if (
            macro.waiter === waiter &&
            (!submitted || !macro.controller.signal.aborted || !macro.clearAllowed || !isCurrentRuntime(macro.owner, macro.epoch))
          ) {
            macro.waiter = null;
            waiter.cancel(error instanceof Error ? error : new Error(String(error)), true);
          }
          throw error;
        } finally {
          if (macro.submission === submission) macro.submission = null;
        }
        if (!messageSkip) macro.skipActive = false;
      },
      macro.controller.signal,
      async () => {
        if (!macro.skipActive) return;
        await clearInputMacroMessageSkip(macro);
      },
    );
    if (inputMacro !== macro) return;
    cancelInputMacro();
    if (result === "primitive") setNotice("Input macro stopped at primitive input");
    else if (result === "timed") setNotice("Input macro stopped at timed input");
    else if (result === "unavailable") setNotice("Input macro stopped while input was unavailable");
  } catch (error) {
    if (inputMacro !== macro || macro.controller.signal.aborted) return;
    cancelInputMacro();
    handleInputError(error, macro.owner, macro.epoch);
  }
}

function cancelInputMacro(options: { waitForBoundary?: boolean } = {}): void {
  const macro = inputMacro;
  if (!macro) return;
  const waitForBoundary = options.waitForBoundary ?? true;
  macro.controller.abort();
  if (!waitForBoundary) {
    macro.clearAllowed = false;
    const waiter = macro.waiter;
    macro.waiter = null;
    waiter?.cancel(new DOMException("Runtime input boundary ended", "AbortError"), true);
  } else {
    macro.waiter?.cancel(new DOMException("Input macro was cancelled", "AbortError"));
  }
  if (macro.cancelTask) return;
  const cancelTask = (async () => {
    if (macro.clearTask) await macro.clearTask;
    else if (macro.skipActive && waitForBoundary) await clearInputMacroMessageSkip(macro);
    else await waitForMacroSubmissionBoundary(macro);
  })();
  macro.cancelTask = cancelTask;
  void cancelTask.catch((error: unknown) => {
    if (isCurrentRuntime(macro.owner, macro.epoch)) {
      setNotice(`Could not cancel input macro: ${error instanceof Error ? error.message : String(error)}`);
    }
  }).finally(() => {
    if (inputMacro !== macro) return;
    inputMacro = null;
    quickUi.updateButtons();
    updateInputAvailability();
  });
}

async function submitSystemCommand(value: string): Promise<void> {
  const owner = currentRuntime();
  const epoch = currentRuntimeEpoch();
  if (!owner || !activeInput) return;
  if (activeInput.timeoutMs !== null) {
    setNotice("System commands are unavailable during timed input");
    return;
  }
  if (replayRecorder.recording) {
    setNotice("Stop replay recording before using system commands");
    return;
  }
  const command = value.slice(1).toUpperCase();
  if (!["CONFIG", "DEBUG", "REBOOT", "QUIT", "EXIT", "OUTPUT", "OUTPUTLOG", "HELP"].includes(command)) {
    setNotice(`Unsupported system command: ${value}`);
    return;
  }
  systemInputBusy = true;
  rollingReplayRecorder.cancel();
  quickUi.updateButtons();
  updateInputAvailability();
  try {
    model.systemLine(value);
    renderConsole();
    switch (command) {
      case "CONFIG":
        setSettingsOpen(true);
        break;
      case "DEBUG":
        if (!editor.activeBundle().debugMode) throw new Error("Enable debug mode and restart the project first");
        await editor.open();
        document.querySelector<HTMLButtonElement>("#editor-tab-debugger-btn")?.click();
        break;
      case "REBOOT":
        await restartSelectedProject();
        break;
      case "QUIT":
      case "EXIT":
        if (globalThis.breraDesktopQuit && globalThis.__BRERA_DESKTOP_NONCE__) {
          await desktopPage.ensure();
          await flushSettingsWrites();
          if (!isCurrentRuntime(owner, epoch)) return;
          await owner.dispose();
          await flushSettingsWrites();
          if (!isCurrentRuntime(owner, epoch)) return;
          try {
            await globalThis.breraDesktopQuit(globalThis.__BRERA_DESKTOP_NONCE__, desktopPage.id);
          } catch (error) {
            if (!isCurrentRuntime(owner, epoch)) return;
            resetActiveRuntime(owner, epoch);
            showLauncherRetry();
            setNotice(error instanceof Error ? error.message : String(error));
          }
        } else {
          if (!await closeActiveGame(owner, epoch)) return;
          showLauncherRetry();
          setNotice("Game closed. Browser tabs must be closed manually.");
        }
        break;
      case "OUTPUT":
      case "OUTPUTLOG":
        if (!activeGame) throw new Error("Console log export is unavailable");
        await exportActiveGameLog(activeGame);
        break;
      case "HELP":
        setNotice("@CONFIG · @DEBUG · @REBOOT · @OUTPUTLOG · @QUIT. Input macros: \\n, (text)*N, and \\e message skipping; Escape cancels.");
        break;
    }
  } catch (error) {
    if (isCurrentRuntime(owner, epoch)) setNotice(error instanceof Error ? error.message : String(error));
  } finally {
    systemInputBusy = false;
    quickUi.updateButtons();
    updateInputAvailability();
    if (activeGame && activeInput && isCurrentRuntime(owner, epoch)) {
      void ensureRollingReplay(owner, epoch).catch(() => rollingReplayRecorder.cancel());
    }
  }
}

type ActiveInputEvent = Extract<VmEvent, { type: "needInput" }>;

let reportedReplayFailure: Error | null = null;

async function settleReplayBoundary(advancingInput = false): Promise<void> {
  if (advancingInput && rollingReplayRecorder.checkingResources) rollingReplayRecorder.cancel();
  await Promise.all([replayRecorder.settleBoundary(), rollingReplayRecorder.settleBoundary()]);
  const failure = replayRecorder.failure;
  if (failure && failure !== reportedReplayFailure) {
    reportedReplayFailure = failure;
    editor.resetReplayControls(`Replay recording stopped: ${failure.message}. Earlier completed steps can still be exported.`);
  }
}

function replayInputCurrent(
  owner: RuntimeController,
  epoch: number,
  inputEvent: ActiveInputEvent,
  current: () => boolean = () => true,
): boolean {
  if (!current() || !isCurrentRuntime(owner, epoch) || activeInput !== inputEvent) return false;
  if (projectSelection?.epoch === launchEpoch && projectSelection.owner === owner) return false;
  try {
    return runtimeState(owner) === "waitingInput";
  } catch {
    return false;
  }
}

async function prepareReplayInput(
  owner: RuntimeController,
  epoch: number,
  inputEvent: ActiveInputEvent,
  input: ReplayInput,
  current?: () => boolean,
  clearDraft?: () => boolean,
): Promise<boolean> {
  if (!replayInputCurrent(owner, epoch, inputEvent, current)) return false;
  await settleReplayBoundary(true);
  if (!replayInputCurrent(owner, epoch, inputEvent, current)) return false;
  recordReplayInput(clearDraft && input.type === "value" ? { ...input, clearDraft: clearDraft() } : input);
  return true;
}

function recordReplayInput(input: ReplayInput): void {
  if (!activeInput || replaySession.playing) return;
  const countdown = inputCountdown.capture();
  const recorded = countdown === null ? input : { ...input, countdown };
  replayRecorder.input(activeInput.generation, activeInput.kind, recorded);
  rollingReplayRecorder.input(activeInput.generation, activeInput.kind, recorded);
}

function clearInputMacroMessageSkip(macro: InputMacroSession): Promise<void> {
  if (macro.clearTask) return macro.clearTask;
  const task = (async () => {
    await waitForMacroSubmissionBoundary(macro);
    if (!macro.skipActive || !macro.clearAllowed || !isCurrentRuntime(macro.owner, macro.epoch)) return;
    await settleReplayBoundary(true);
    if (!macro.skipActive || !macro.clearAllowed || !isCurrentRuntime(macro.owner, macro.epoch)) return;
    macro.skipActive = false;
    const inputEvent = activeInput;
    const stableWait = inputEvent !== null && runtimeState(macro.owner) === "waitingInput";
    await clearRuntimeMacroMessageSkip(macro.owner);
    if (
      !stableWait ||
      !isCurrentRuntime(macro.owner, macro.epoch) ||
      activeInput !== inputEvent ||
      runtimeState(macro.owner) !== "waitingInput" ||
      replaySession.playing
    ) return;
    if (!replayRecorder.recording && !rollingReplayRecorder.recording) return;
    const runtimeBytes = await snapshotRuntime(macro.owner);
    if (
      !isCurrentRuntime(macro.owner, macro.epoch) ||
      activeInput !== inputEvent ||
      runtimeState(macro.owner) !== "waitingInput" ||
      replaySession.playing
    ) return;
    const consoleSnapshot = model.snapshot();
    const consoleState = model.logText();
    const hostLine = runtimeHostLineString(macro.owner);
    const input = { type: "macroSkipClear", ...(hostLine === undefined ? {} : { hostLine }) } as const;
    const handle = runtimeReplaySharedMemoryNextHandle(macro.owner);
    const digests = {};
    const recorded = [replayRecorder, rollingReplayRecorder].every(recorder => !recorder.recording ||
      recorder.control(inputEvent!.generation, inputEvent!.kind, input, consoleSnapshot, runtimeBytes, consoleState, handle, digests, captureReplayPrompt()));
    if (!recorded) {
      replayRecorder.cancel();
      rollingReplayRecorder.cancel();
      setNotice("Replay recording stopped after an input macro control crossed an input transition");
    }
  })();
  macro.clearTask = task;
  void task.then(
    () => { if (macro.clearTask === task) macro.clearTask = null; },
    () => { if (macro.clearTask === task) macro.clearTask = null; },
  );
  return task;
}

function createInputMacroWaiter(macro: InputMacroSession, generation: string): InputMacroWaiter {
  let resolveWait!: (event: Extract<VmEvent, { type: "needInput" }>) => void;
  let rejectWait!: (error: Error) => void;
  let resolveBoundary!: () => void;
  let promiseSettled = false;
  let boundarySettled = false;
  const promise = new Promise<Extract<VmEvent, { type: "needInput" }>>((resolve, reject) => {
    resolveWait = resolve;
    rejectWait = reject;
  });
  const boundary = new Promise<void>((resolve) => { resolveBoundary = resolve; });
  void promise.catch(() => undefined);
  const waiter: InputMacroWaiter = {
    generation,
    promise,
    boundary,
    resolve: (event) => {
      if (!promiseSettled) {
        promiseSettled = true;
        resolveWait(event);
      }
      if (!boundarySettled) {
        boundarySettled = true;
        resolveBoundary();
      }
    },
    cancel: (error, settleBoundary = false) => {
      if (!promiseSettled) {
        promiseSettled = true;
        rejectWait(error);
      }
      if (settleBoundary && !boundarySettled) {
        boundarySettled = true;
        resolveBoundary();
      }
    },
  };
  macro.waiter = waiter;
  return waiter;
}

async function waitForMacroSubmissionBoundary(macro: InputMacroSession): Promise<void> {
  if (macro.submission) await macro.submission.catch(() => undefined);
  const waiter = macro.waiter;
  if (waiter) {
    await waiter.boundary;
    if (macro.waiter === waiter) macro.waiter = null;
  }
}

function recordReplayTimeout(inputEvent: Extract<VmEvent, { type: "needInput" }> | null): void {
  if (!inputEvent || inputEvent.timeoutMs === null) return;
  if (replaySession.playing) return;
  replayRecorder.timeout(inputEvent.generation, inputEvent.kind);
  rollingReplayRecorder.timeout(inputEvent.generation, inputEvent.kind);
}

function clearInputExpiryTimer(): void {
  if (inputExpiryTimer !== null) window.clearTimeout(inputExpiryTimer);
  inputExpiryTimer = null;
  inputExpiryRuntime = null;
  inputExpiryRuntimeEpoch = null;
  inputExpiryGeneration = null;
}

function scheduleInputExpiry(
  runtime: RuntimeController,
  inputEvent: Extract<VmEvent, { type: "needInput" }>,
  preserveElapsed = false,
): void {
  clearInputExpiryTimer();
  if (!preserveElapsed) inputExpiryElapsed = false;
  if (inputEvent.timeoutMs === null) return;
  const runtimeEpoch = activeGame?.runtime === runtime ? activeGame.runtimeEpoch : null;
  if (runtimeEpoch === null) return;
  const generation = String(inputEvent.generation);
  inputExpiryRuntime = runtime;
  inputExpiryRuntimeEpoch = runtimeEpoch;
  inputExpiryGeneration = generation;
  const check = (): void => {
    inputExpiryTimer = null;
    if (
      activeInput === null ||
      activeInput !== inputEvent ||
      inputExpiryRuntime !== runtime ||
      inputExpiryRuntimeEpoch !== runtimeEpoch ||
      inputExpiryGeneration !== generation ||
      !isCurrentRuntime(runtime, runtimeEpoch)
    ) {
      clearInputExpiryTimer();
      return;
    }
    let state: ReturnType<typeof runtimeState>;
    try {
      state = runtimeState(runtime);
    } catch {
      clearInputExpiryTimer();
      return;
    }
    if (state === "waitingInput") {
      if (runtimeInputTimerHeld(runtime)) {
        inputExpiryTimer = window.setTimeout(check, 100);
        return;
      }
      const remaining = runtimeInputTimeoutRemaining(runtime);
      if (remaining !== null && remaining <= 0) {
        clearInputExpiryTimer();
        expireInputPresentation();
        return;
      }
      inputExpiryTimer = window.setTimeout(
        check,
        remaining === null ? 100 : Math.min(Math.max(10, remaining + 10), 1000),
      );
      return;
    }
    if (state === "reloading" || state === "ready") {
      inputExpiryTimer = window.setTimeout(check, 100);
      return;
    }
    clearInputExpiryTimer();
    recordReplayTimeout(activeInput);
    clearInputPresentation();
  };
  inputExpiryTimer = window.setTimeout(
    check,
    Math.min(
      Math.max(0, runtimeInputTimeoutRemaining(runtime) ?? inputEvent.timeoutMs),
      0x7fff_ffff,
    ),
  );
}

function reloadInProgress(): boolean {
  return reloadBusy || (reloadTransaction !== null && isCurrentRuntime(reloadTransaction.runtime, reloadTransaction.epoch));
}

function inputInteractionBlocked(ignorePendingMap = false): boolean {
  return (
    inputExpiryElapsed || (!ignorePendingMap && pendingMapInput !== null) || runtimeExit !== null || inputMacro !== null || systemInputBusy ||
    projectSwitcherOpen || projectSwitcherResuming() ||
    app?.classList.contains("loading") === true ||
    projectSelection?.epoch === launchEpoch ||
    quickUi.busy() ||
    reloadInProgress() ||
    sourceReloadBusy ||
    replaySession.blocksInput
  );
}

function updateInputAvailability(): void {
  if (app?.classList.contains("loading") !== true) quickUi.updateButtons();
  editor.setInteractionBlocked(runtimeExit !== null || inputMacro !== null || projectSwitcherOpen || projectSelection?.epoch === launchEpoch);
  editor.resetReplayControls();
  const disabled = inputInteractionBlocked() || !activeInput?.acceptInput;
  if (input) input.disabled = disabled;
  if (send) send.disabled = disabled;
  updateRuntimePresentation();
  scheduleConsoleRender();
}

function updateRuntimePresentation(): void {
  manageSaves.disabled = !activeGame?.visible() || inputInteractionBlocked() || replaySession.playing;
  if (confirmRuntimeExit) {
    confirmRuntimeExit.hidden = runtimeExit === null || runtimeExit.started;
    confirmRuntimeExit.textContent = runtimeExit?.restart ? "Restart" : "Exit";
    confirmRuntimeExit.disabled = runtimeExit?.confirmed === true;
  }
  if (cancelProjectButton) cancelProjectButton.hidden = projectSelection === null || projectSelection.committed;
  if (cancelExtensionButton) cancelExtensionButton.hidden = extensionSelection === null;
  const loading = app?.classList.contains("loading") === true;
  if (toolbarSelect) {
    toolbarSelect.hidden = globalThis.__BRERA_LAUNCHER__ === true || activeGame === null ||
      (!projectSwitcherOpen && loading && cancelProjectButton?.hidden === false);
    toolbarSelect.disabled = runtimeExit !== null || loading || systemInputBusy || extensionSelection !== null || projectSelection?.epoch === launchEpoch ||
      quickUi.busy() || reloadInProgress() || sourceReloadBusy || replaySession.blocksInput;
  }
  startProject.disabled = !chosenProject || loading || projectSelection !== null || extensionSelection !== null;
  if (restartExtensions) {
    restartExtensions.disabled = !activeGame?.source || toolbarSelect?.disabled === true || inputMacro !== null || extensionSelection !== null;
  }
  const busy =
    !loading && (projectSelection !== null || runtimeExit !== null || inputMacro !== null || systemInputBusy || quickUi.busy() || reloadInProgress() || sourceReloadBusy || replaySession.blocksInput);
  const waiting = !loading && !busy && activeInput !== null;
  const state = loading
    ? "Loading"
    : busy
      ? "Busy"
      : waiting
        ? "Waiting"
        : activeGame ? runtimeState(activeGame.runtime) === "faulted" ? "Faulted" : "Running" : "Idle";
  app?.classList.toggle("runtime-loading", loading);
  app?.classList.toggle("runtime-busy", busy);
  app?.classList.toggle("input-waiting", waiting);
  if (app) app.dataset.state = state.toLowerCase();
  for (const control of [inputForm, inputToggle]) {
    if (!control) continue;
    control.dataset.runtimeState = state;
  }
}

function isBlankConsoleClick(event: MouseEvent): boolean {
  if (document.getSelection()?.isCollapsed === false) return false;
  if (consoleElement && event.target === consoleElement) return event.offsetX < consoleElement.clientWidth;
  return event.target instanceof Element && event.target.matches(".console-line, .console-line > .console-space");
}

function submitConsoleMouse(
  value: string | null,
  event: MouseEvent,
  mapColor: Promise<number>,
  cancelRead: () => void,
): boolean {
  const activeRuntime = currentRuntime();
  const gesture = primitivePointerGesture;
  if (gesture?.consumed && gesture.owner === activeRuntime && gesture.epoch === currentRuntimeEpoch() &&
    gesture.source.button === event.button &&
    (event instanceof PointerEvent ? event.pointerId === gesture.source.pointerId : event.type === "contextmenu" || event.detail > 0)) {
    clearPointerGesture();
    cancelRead();
    return true;
  }
  if (!useMouseEnabled || !activeRuntime || inputInteractionBlocked() || !activeInput?.acceptInput || pendingMapInput) return false;
  if (runtimeState(activeRuntime) !== "waitingInput") {
    recordReplayTimeout(activeInput);
    clearInputPresentation();
    cancelRead();
    return true;
  }
  const bounds = consoleElement?.getBoundingClientRect();
  const cbg = bounds && consoleElement
    ? activeGame?.adapter.clientBackground?.buttonAt(
      Math.trunc(event.clientX - bounds.left - consoleElement.clientLeft),
      Math.trunc(event.clientY - bounds.top - consoleElement.clientTop),
    ) ?? -1
    : -1;
  if (cbg >= 0) {
    value = String(cbg);
    cancelRead();
    mapColor = Promise.resolve(0);
  }
  const epoch = currentRuntimeEpoch();
  const inputEvent = activeInput;
  const draft = input?.value;
  const draftRevision = textBoxRevision;
  if (inputEvent.timeoutMs !== null && (runtimeInputTimeoutRemaining(activeRuntime) ?? 0) <= 0) {
    cancelRead();
    return true;
  }
  const button = [1, 3, 2][event.button];
  if (button === undefined) return false;
  if (!inputEvent.canClick && event.button === 0) {
    if (value === null && (inputEvent.kind !== "string" || !clickEmptyString?.checked || !isBlankConsoleClick(event))) return false;
    cancelRead();
    submitConsoleChoice(value ?? "", true);
    return true;
  }
  if (!inputEvent.canClick && (event.button !== 1 || value === null)) return false;
  const modifiers = BigInt(
    (event.shiftKey ? 0x1_0000 : 0) |
      (event.ctrlKey ? 0x2_0000 : 0) |
      (event.altKey ? 0x4_0000 : 0),
  );
  const pending: PendingMapInput = {
    runtime: activeRuntime,
    generation: String(inputEvent.generation),
    releaseTimer: holdRuntimeInputTimer(activeRuntime),
    cancelRead,
    timeout: window.setTimeout(() => {
      if (pendingMapInput !== pending) return;
      cancelPendingMapInput();
      updateInputAvailability();
      setNotice("Image map input timed out");
    }, MAP_INPUT_TIMEOUT_MS),
  };
  pendingMapInput = pending;
  updateInputAvailability();
  void mapColor
    .then((color) => {
      if (
        pendingMapInput !== pending ||
        currentRuntime() !== activeRuntime ||
        currentRuntimeEpoch() !== epoch ||
        activeInput !== inputEvent ||
        inputInteractionBlocked(true) ||
        String(activeInput.generation) !== pending.generation
      )
        return false;
      const mouse = {
        button,
        modifiers,
        mapColor: BigInt(color),
        selectedText: value,
      };
      const replayInput = { type: "mouse", value: value ?? "", mouse } as const;
      return submitMouseInput(
        activeRuntime,
        value ?? "",
        mouse,
        async () => {
          const accepted = await prepareReplayInput(
            activeRuntime,
            epoch,
            inputEvent,
            replayInput,
            () => pendingMapInput === pending && !inputInteractionBlocked(true),
          );
          if (accepted) {
            beginValueSubmission(draft, draftRevision);
          }
          return accepted;
        },
      );
    })
    .catch((error: unknown) => {
      if (pendingMapInput === pending) handleInputError(error, activeRuntime, epoch);
    })
    .finally(() => {
      if (pendingMapInput === pending) {
        cancelPendingMapInput();
        updateInputAvailability();
      }
    });
  return true;
}

function cancelPendingMapInput(): void {
  const pending = pendingMapInput;
  pendingMapInput = null;
  if (pending) {
    window.clearTimeout(pending.timeout);
    pending.cancelRead();
    pending.releaseTimer();
  }
}

function beginValueSubmission(draft = input?.value, revision = textBoxRevision): void {
  if (input && input.value === draft && textBoxRevision === revision) input.value = "";
  beginInputSubmission();
}

function beginInputSubmission(): void {
  restartedWithoutInput = false;
  submittedTextBoxPosition = activeInput && activeGame ? { runtime: activeGame.runtime, generation: activeInput.generation, position: activeTextBoxPosition } : null;
  clearInputPresentation(true);
}

function choiceInputContext(event: Extract<VmEvent, { type: "needInput" }>): string | undefined {
  return event.inputSite === undefined ? undefined : `${event.kind}:${event.inputSite}`;
}

function clearInputPresentation(preserveChoices = false): void {
  if (!preserveChoices) submittedTextBoxPosition = null;
  if (activeInput) replaySession.inputChanged();
  cancelPendingMapInput();
  clearInputExpiryTimer();
  inputExpiryElapsed = false;
  activeInput = null;
  if (preserveChoices) model.suspendChoices();
  else model.deactivateChoices();
  renderer?.setAnimationInterval(null);
  islandRenderer?.setAnimationInterval(null);
  activeGame?.adapter.clientBackground?.setInputWait(false);
  renderConsole();
  setStatus("Running");
  if (status) {
    delete status.dataset.inputGeneration;
    delete status.dataset.inputAccepted;
    delete status.dataset.inputKind;
    delete status.dataset.inputTimeoutMs;
  }
  if (input) input.disabled = true;
  if (input) input.title = "";
  if (send) send.disabled = true;
  activeTextBoxPosition = null;
  applyTextBoxPosition(null);
  updateRuntimePresentation();
}

function expireInputPresentation(): void {
  inputExpiryElapsed = true;
  inputCountdown.dispose();
  renderer?.setAnimationInterval(null);
  islandRenderer?.setAnimationInterval(null);
  activeGame?.adapter.clientBackground?.setInputWait(false);
  renderConsole();
  setStatus("Running");
  if (status) {
    delete status.dataset.inputGeneration;
    delete status.dataset.inputAccepted;
    delete status.dataset.inputKind;
    delete status.dataset.inputTimeoutMs;
  }
  if (input) input.disabled = true;
  if (input) input.title = "";
  if (send) send.disabled = true;
  activeTextBoxPosition = null;
  applyTextBoxPosition(null);
  updateRuntimePresentation();
}

function isCurrentRuntime(activeRuntime: RuntimeController, epoch: number): boolean {
  return activeGame?.runtime === activeRuntime && activeGame.runtimeEpoch === epoch;
}

async function exportActiveGameLog(game: ActiveGameRecord): Promise<void> {
  if (!game.current()) return;
  if (game.provider.writable || memoryOnly?.checked) {
    await game.adapter.capabilities.outputLog?.("emuera.log", false, game.projectName, "");
  } else if (!globalThis.__BRERA_DESKTOP_NONCE__) {
    downloadFile(outputLogBytes(model.committedDisplayLogText(), true), "emuera.log");
  } else {
    throw new Error("The project is read-only; use Copy Console to export the log");
  }
}

function handleInputError(
  error: unknown,
  activeRuntime: RuntimeController,
  epoch: number,
): void {
  if (
    !isCurrentRuntime(activeRuntime, epoch) ||
    projectSelection?.epoch === launchEpoch ||
    app?.classList.contains("loading") === true
  ) {
    return;
  }
  const message = error instanceof Error ? error.message : String(error);
  setStatus(activeInput ? "Waiting input" : message);
  if (input) {
    updateInputAvailability();
    input.title = message;
  }
  updateInputAvailability();
  if (shouldFocusCommandInput()) input?.focus();
}

function expandOutputRule(pattern: string, target: ConsoleModel): string {
  const length = replaySession.playback?.nextRuleLength();
  if (length !== undefined) return pattern ? pattern.repeat(Math.ceil(length / pattern.length)).slice(0, length) : "";
  const text = target.expandRule(pattern);
  replayRecorder.rule(text.length);
  rollingReplayRecorder.rule(text.length);
  return text;
}

function renderConsole(): void {
  if (consoleRenderFrame !== null) {
    cancelAnimationFrame(consoleRenderFrame);
    consoleRenderFrame = null;
  }
  renderConsoleNow();
}

function captureReplayPrompt(): QuickPrompt {
  return { value: input?.value ?? "", position: activeInput?.acceptInput ? activeTextBoxPosition : pendingTextBoxPosition };
}

function restorePrompt(prompt?: QuickPrompt): void {
  textBoxRevision += 1;
  submittedTextBoxPosition = null;
  if (input) input.value = prompt?.value ?? "";
  pendingTextBoxPosition = prompt?.position ?? null;
  activeTextBoxPosition = null;
  applyTextBoxPosition(null);
}

function prepareConsoleRestore(snapshot: ConsoleSnapshot, prompt?: QuickPrompt): () => void {
  const next = new ConsoleModel(expandOutputRule);
  const { buttonWrap, compatiLinefeedAs1739 } = model.physicalWrapOptions;
  next.setWrapOptions(buttonWrap, compatiLinefeedAs1739);
  next.setLayoutMeasure(consoleLayoutMeasure);
  next.restore(snapshot);
  return () => {
    model = next;
    modelGeneration += 1;
    restorePrompt(prompt);
    activeGame?.adapter.resetRedraw(model.redrawEnabled);
    viewport?.sync();
    renderer?.setWrapOptions(model.physicalWrapOptions);
    islandRenderer?.setWrapOptions(model.physicalWrapOptions);
  };
}

function rebindConsoleChoices(event: Extract<VmEvent, { type: "needInput" }>): void {
  if (event.kind === "enterKey" || event.kind === "anyKey") model.rebindActiveChoices(event.generation, false);
  else model.rebindActiveChoices(event.generation, event.acceptButtons, choiceInputContext(event));
}

function resetConsoleModel(): void {
  modelGeneration += 1;
  model.reset();
  activeGame?.adapter.resetRedraw(model.redrawEnabled);
}

function restoreConsoleModel(snapshot: ConsoleSnapshot): void {
  modelGeneration += 1;
  model.restore(snapshot);
  if (activeInput) rebindConsoleChoices(activeInput);
  activeGame?.adapter.resetRedraw(model.redrawEnabled);
}

function queueOutputLogWrite(
  owner: RuntimeController,
  provider: FileProvider,
  path: string,
  signal: AbortSignal | undefined,
  operation: (assertOwned: () => Promise<void>) => Promise<boolean>,
): Promise<boolean> {
  let tails = outputLogWriteTails.get(owner);
  if (!tails) {
    tails = new Map();
    outputLogWriteTails.set(owner, tails);
  }
  const previous = tails.get(path) ?? Promise.resolve();
  const run = () =>
    signal?.aborted
      ? false
      : withOutputLogLock(provider, path, operation, signal);
  const result = previous.then(run, run);
  const tail = result.then(() => undefined, () => undefined);
  tails.set(path, tail);
  void tail.then(() => {
    if (tails.get(path) === tail) tails.delete(path);
  });
  return result;
}

async function withOutputLogLock<T>(
  provider: FileProvider,
  path: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  signal?.throwIfAborted();
  return withProviderWriteLock(
    provider.physicalWriteIdentity ?? provider.identity,
    `output-log\0${overlayPathKey(path)}`,
    operation,
    signal,
  );
}

function renderConsoleNow(): void {
  applySurfaceBackground();
  inputCountdown.schedule();
  const activeRuntime = currentRuntime();
  const choicesClickable = !inputInteractionBlocked() && model.choicesClickable && activeInput !== null && activeRuntime !== null &&
    runtimeState(activeRuntime) === "waitingInput";
  renderer?.render(
    model.lines,
    model.activeChoiceGeneration,
    choicesClickable,
    activeInput?.kind ?? null,
  );
  islandRenderer?.render(
    model.islandLines,
    model.activeChoiceGeneration,
    choicesClickable,
    activeInput?.kind ?? null,
  );
  activeGame?.adapter.clientBackground?.syncDepths();
}

function scheduleConsoleRender(): void {
  if (consoleRenderFrame !== null || (!model.redrawEnabled && !activeInput)) return;
  consoleRenderFrame = requestAnimationFrame(() => {
    consoleRenderFrame = null;
    if (model.redrawEnabled || activeInput) renderConsoleNow();
  });
}

function applyConsoleDisplay(config: ConsoleDisplay): void {
  setInputPolicy(config.useMouse, config.useKeyMacro);
  model.setWrapOptions(config.buttonWrap, config.legacyLinefeed, config.maxLog);
  if (!consoleElement) return;
  const style = consoleElement.style;
  const sharedStyle = consoleElement.parentElement?.style;
  defaultConsoleBackground = config.backgroundColor;
  const setPixels = (name: string, value: number): void => {
    const next = value > 0 ? `${value}px` : null;
    if (next === null) {
      style.removeProperty(name);
      sharedStyle?.removeProperty(name);
    } else {
      style.setProperty(name, next);
      sharedStyle?.setProperty(name, next);
    }
  };
  consoleElement.classList.toggle("emuera-sized", config.windowX > 0);
  consoleElement.classList.toggle("emuera-resizable", config.sizableWindow);
  setPixels("--emuera-window-width", config.windowX);
  setPixels("--emuera-window-height", config.windowY);
  setPixels("--emuera-font-size", config.fontSize);
  setPixels("--emuera-line-height", config.lineHeight);
  const fontFamily = `${JSON.stringify(config.fontName)}, "Brera Era Mono", ui-monospace, monospace`;
  const foreground = cssRgb(config.foregroundColor);
  const background = cssRgb(config.backgroundColor);
  style.setProperty("--emuera-font-family", fontFamily);
  style.setProperty("--emuera-foreground", foreground);
  style.setProperty("--emuera-background", background);
  sharedStyle?.setProperty("--emuera-font-family", fontFamily);
  sharedStyle?.setProperty("--emuera-foreground", foreground);
  sharedStyle?.setProperty("--emuera-background", background);
  consoleLayoutMeasure?.refresh();
  model.setLayoutMeasure(consoleLayoutMeasure);
  renderer?.setWrapOptions(model.physicalWrapOptions);
  islandRenderer?.setWrapOptions(model.physicalWrapOptions);
  applyConsoleHeightMode();
}

function cssRgb(color: number): string {
  return `rgb(${(color >> 16) & 0xff} ${(color >> 8) & 0xff} ${color & 0xff})`;
}

function applySurfaceBackground(): void {
  if (consoleElement) {
    consoleElement.style.setProperty(
      "--emuera-background",
      cssRgb(model.surfaceBackground ?? defaultConsoleBackground),
    );
  }
}

function applyConsoleHeightMode(): void {
  consoleElement?.classList.toggle(
    "console-height-maximized",
    maximizeConsoleHeight?.checked ?? true,
  );
}

function resetConsoleDimensions(): void {
  clearConsoleDimensions();
  applyConsoleHeightMode();
  viewport?.sync();
}

function positionConsoleSize(): void {
  if (!consoleSize || !consoleElement || !playfield || consoleSize.hidden) return;
  const consoleBounds = consoleElement.getBoundingClientRect();
  const playfieldBounds = playfield.getBoundingClientRect();
  const gap = 6;
  const right = consoleBounds.right - playfieldBounds.left + gap;
  const left = consoleBounds.left - playfieldBounds.left - consoleSize.offsetWidth - gap;
  const fitsRight = right + consoleSize.offsetWidth <= playfieldBounds.width - gap;
  const fitsLeft = left >= gap;
  consoleSize.style.visibility = fitsRight || fitsLeft ? "visible" : "hidden";
  if (!fitsRight && !fitsLeft) return;
  consoleSize.style.left = `${fitsRight ? right : left}px`;
  consoleSize.style.top = `${Math.max(gap, consoleBounds.top - playfieldBounds.top + gap)}px`;
}

function applyConsoleSizeVisibility(): void {
  if (!consoleSize) return;
  consoleSize.hidden = !(showConsoleSize?.checked ?? false);
  positionConsoleSize();
}

function clearConsoleDimensions(): void {
  consoleElement?.style.removeProperty("width");
  consoleElement?.style.removeProperty("height");
}

interface ReloadBuild {
  report: ExtensionReport;
  project: ProgramBundle;
  bundle: ProgramBundle;
  workspace: EditorSourceWorkspace;
  extension: LoadedExtensionSelection | null;
  scanReceipt: ProviderScanReceipt;
  scanInventory: string;
  resources: string;
}

interface ReloadRevision {
  readonly source: string;
  readonly resources: string;
  readonly inventory: string;
  readonly receipts: readonly ProviderScanReceipt[];
  readonly manifests: readonly ProviderScanReceipt[];
  readonly projectResources: ResourceInventory;
  readonly extensionResources: ResourceInventory[];
}

interface ReloadWatch {
  revision(options?: RevisionOptions, candidate?: ReloadBuild, localResourceMaxAgeMs?: number): Promise<ReloadRevision>;
  rebuild(options?: ProjectScanOptions): Promise<ReloadBuild>;
  accept(build: ReloadBuild, revision: ReloadRevision): void;
  acceptResources(revision: ReloadRevision): void;
  writtenRevision(before: ReloadRevision, write: SourceWriteReceipt, signal?: AbortSignal): Promise<ReloadRevision | null>;
  resourcesChanged(revision: ReloadRevision): boolean;
  setFingerprintProvider(provider: FileProvider): void;
  invalidateFingerprint(): void;
  resourceInventory(fingerprint: string): ResourceInventory;
  captureResources(revision: ReloadRevision, options?: ProviderRequestOptions): Promise<ResourceInventory>;
  fingerprint(bundle: ProgramBundle, options?: ProviderRequestOptions, inventory?: ResourceInventory): Promise<string>;
  verifyFingerprint(bundle: ProgramBundle, options?: ProviderRequestOptions): Promise<string>;
  selectedExtension(): LoadedExtensionSelection | null;
}

let reloadRevision: ReloadRevision | null = null;
let rejectedReload: { revision: ReloadRevision; input?: ActiveInputEvent | null } | null = null;
const HOT_RELOAD_STABLE_BUILD_ATTEMPTS = 3;
const PROJECT_STABLE_SELECTION_ATTEMPTS = 3;

class ExtensionSelectionChangedError extends Error {
  constructor(message = "extension package membership changed; reselect the project") {
    super(message);
    this.name = "ExtensionSelectionChangedError";
  }
}

function createReloadWatch(
  provider: FileProvider,
  initialProject: ProgramBundle,
  initialReceipt: ProviderScanReceipt,
  initialExtension: LoadedExtensionSelection | null,
  projectName: string,
  sources: readonly ExtensionSource[],
): ReloadWatch {
  let project = initialProject;
  let projectReceipt = initialReceipt;
  let loadedExtension = initialExtension;
  let acceptedResources: string | null = null;
  let fingerprintProvider = provider;
  const fingerprintInventories = new Map<string, ResourceInventory>();
  const localResourceChecks = new WeakMap<FileProvider, { inventory: ResourceInventory; checkedAt: number }>();
  const readResources = async (resourceProvider: FileProvider, options: ProviderRequestOptions, maxAgeMs: number) => {
    if (resourceProvider.kind !== "local") return providerResourceInventory(resourceProvider, options);
    const checkedAt = performance.now();
    const previous = localResourceChecks.get(resourceProvider);
    if (previous && checkedAt - previous.checkedAt < maxAgeMs) return previous.inventory;
    const inventory = await providerResourceInventory(resourceProvider, options);
    options.signal?.throwIfAborted();
    localResourceChecks.set(resourceProvider, { inventory, checkedAt });
    return inventory;
  };
  const revision = async (options: RevisionOptions = {}, candidate?: ReloadBuild, localResourceMaxAgeMs = 0) => {
    const selectedProject = candidate?.project ?? project;
    const selectedExtension = candidate ? candidate.extension : loadedExtension;
    options.signal?.throwIfAborted();
    provider.invalidate?.();
    for (const source of selectedExtension?.sources ?? []) source.root.invalidate?.();
    for (const extension of selectedExtension?.extensions ?? []) {
      extension.provider.invalidate?.();
    }
    if (acceptedResources !== null || candidate !== undefined) {
      const root = await gameExtensionRoot(provider, options.signal);
      if (root?.identity !== sources.find(source => source.automatic)?.root.identity) {
        throw new ExtensionSelectionChangedError();
      }
      if (!selectedExtension && sources.length && (await discoverEnabledManifests(sources, options.signal ? { signal: options.signal } : {})).length) {
        throw new ExtensionSelectionChangedError();
      }
    }
    const projectPaths = bundlePaths(selectedProject, candidate?.scanReceipt ?? projectReceipt);
    const { source: projectSource, inventory: projectInventory } = await captureProjectRevision(
      provider, projectPaths, options, options.onPhase,
    );
    const values = [projectSource.revision];
    const receipts = [projectSource.receipt];
    const manifests: ProviderScanReceipt[] = [];
    const inventories = [projectInventory];
    options.onPhase?.("resources");
    const projectResources = await readResources(provider, options, localResourceMaxAgeMs);
    const resources = [projectResources.revision];
    const extensionResources: ResourceInventory[] = [];
    if (selectedExtension) {
      options.onPhase?.("extensions");
      for (const source of selectedExtension.sources) {
        const manifestPaths = source.automatic ? [] : ["extension.json"];
        if (source.collection) {
          const members = extensionCollectionEntries(await abortable(
            source.root.list("", options.signal, options.onProgress), options.signal,
          )).map(entry => entry.path);
          inventories.push(await digest(encodePacket(members)));
          manifestPaths.push(...members.map(path => path + "/extension.json"));
        }
        const snapshot = await captureProviderFileRevision(source.root, manifestPaths, options);
        manifests.push(snapshot.receipt);
        values.push(snapshot.revision);
      }
      for (const extension of selectedExtension.extensions) {
        const extensionPaths = bundlePaths(extension.bundle, extension.scanReceipt);
        const { source, inventory: extensionInventory } = await captureProjectRevision(extension.provider, extensionPaths, options);
        values.push(source.revision);
        receipts.push(source.receipt);
        inventories.push(extensionInventory);
        const inventory = await readResources(extension.provider, options, localResourceMaxAgeMs);
        extensionResources.push(inventory);
        resources.push(inventory.revision);
      }
    }
    return {
      source: await digest(encodePacket(values)),
      resources: await digest(encodePacket(resources)),
      inventory: await digest(encodePacket(inventories)),
      receipts,
      manifests,
      projectResources,
      extensionResources,
    };
  };
  return {
    revision,
    async rebuild(options: ProjectScanOptions = {}) {
      options.signal?.throwIfAborted();
      provider.invalidate?.();
      for (const source of loadedExtension?.sources ?? []) source.root.invalidate?.();
      for (const extension of loadedExtension?.extensions ?? []) {
        extension.provider.invalidate?.();
      }
      const resourceOptions = options.signal ? { signal: options.signal } : {};
      const resources = await resourceRevisionForSelection(provider, loadedExtension, resourceOptions);
      const scanned = await scanProviderBundleSnapshot(provider, options);
      const nextProject = scanned.bundle;
      const nextExtension = loadedExtension
        ? await loadExtensionSources(loadedExtension.sources, options)
        : null;
      if (nextExtension?.signature !== loadedExtension?.signature) {
        throw new ExtensionSelectionChangedError();
      }
      if (nextExtension) assertExtensionTargets(manifestsOf(nextExtension), nextProject, projectName);
      const { workspace, bundle, report } = await sourceWorkspace(provider, nextProject, nextExtension, debugMode?.checked ?? false, options.signal);
      return {
        project: nextProject,
        report,
        bundle,
        workspace,
        extension: nextExtension,
        scanReceipt: scanned.receipt,
        scanInventory: await scanInventoryFingerprint(scanned.inventory, nextExtension),
        resources,
      };
    },
    accept(build, accepted) {
      project = build.project;
      projectReceipt = build.scanReceipt;
      loadedExtension = build.extension;
      acceptedResources = accepted.resources;
    },
    acceptResources(accepted) {
      acceptedResources = accepted.resources;
    },
    async writtenRevision(before, write, signal) {
      const providers = [provider, ...(loadedExtension?.extensions ?? []).map(extension => extension.provider)];
      const owner = providers.indexOf(write.provider);
      if (owner < 0 || !before.receipts[owner]?.files?.some(file => file.path === write.path)) return null;
      const expected = before.receipts.map((receipt, index) => index !== owner ? receipt : {
        ...receipt,
        files: receipt.files!.map(file => file.path === write.path ? { ...file, digest: write.digest } : file),
      });
      const after = await revision(signal ? { signal } : {});
      if (after.inventory !== before.inventory || after.resources !== before.resources ||
        after.receipts.length !== expected.length ||
        !expected.every((receipt, index) => providerSourceReceiptMatches(receipt, after.receipts[index]!)) ||
        before.manifests.length !== after.manifests.length ||
        !before.manifests.every((receipt, index) => providerSourceReceiptMatches(receipt, after.manifests[index]!))) return null;
      return after;
    },
    resourcesChanged(next) {
      return acceptedResources !== null && acceptedResources !== next.resources;
    },
    setFingerprintProvider(next) {
      fingerprintProvider = next;
    },
    invalidateFingerprint() {
      fingerprintProvider.invalidate?.();
    },
    resourceInventory(fingerprint) {
      const inventory = fingerprintInventories.get(fingerprint);
      if (!inventory) throw new Error("Project resource snapshot is unavailable; reload before replaying.");
      return inventory;
    },
    async captureResources(revision, options) {
      if (!loadedExtension && fingerprintProvider === provider) return revision.projectResources;
      fingerprintProvider.invalidate?.();
      return providerResourceInventory(fingerprintProvider, options);
    },
    async fingerprint(bundle, options, inventory) {
      const result = await runtimeProjectFingerprintWithInventory(bundle, fingerprintProvider, loadedExtension, options, inventory);
      fingerprintInventories.delete(result.fingerprint);
      fingerprintInventories.set(result.fingerprint, result.inventory);
      const active = replayIdentityStore.current?.fingerprint;
      while (fingerprintInventories.size > 4) {
        const stale = [...fingerprintInventories.keys()].find((key) => key !== active && key !== result.fingerprint);
        if (stale === undefined) break;
        fingerprintInventories.delete(stale);
      }
      return result.fingerprint;
    },
    verifyFingerprint(bundle, options) {
      fingerprintProvider.invalidate?.();
      return runtimeProjectFingerprint(bundle, fingerprintProvider, loadedExtension, options);
    },
    selectedExtension() {
      return loadedExtension;
    },
  };
}

function sameReloadRevision(left: ReloadRevision, right: ReloadRevision): boolean {
  return left.source === right.source &&
    left.resources === right.resources &&
    left.inventory === right.inventory;
}

async function rebuildStable(
  watch: ReloadWatch,
  current: () => boolean,
  signal?: AbortSignal,
): Promise<{ build: ReloadBuild; revision: ReloadRevision } | null> {
  for (let attempt = 0; attempt < HOT_RELOAD_STABLE_BUILD_ATTEMPTS; attempt += 1) {
    const build = await watch.rebuild(signal ? { signal } : {});
    let accepted = false;
    try {
      if (!current()) return null;
      const verified = await watch.revision(signal ? { signal } : {}, build);
      if (!current()) return null;
      if (reloadBuildCurrent(build, verified)) {
        accepted = true;
        return { build, revision: verified };
      }
    } finally {
      if (!accepted) await closeSourceWorkspace(build.workspace);
    }
  }
  throw new Error("files kept changing during hot reload; retrying");
}

function reloadSourcesCurrent(
  project: ProviderScanReceipt,
  extension: LoadedExtensionSelection | null,
  revision: ReloadRevision,
): boolean {
  return Boolean(revision.receipts[0] && providerSourceReceiptMatches(project, revision.receipts[0])) &&
    (!extension || (extension.extensions.every((selected, index) => Boolean(selected.scanReceipt &&
      revision.receipts[index + 1] &&
      providerSourceReceiptMatches(selected.scanReceipt, revision.receipts[index + 1]!))) &&
      extension.sources.every((source, index) => Boolean(revision.manifests[index] &&
        providerSourceReceiptMatches(source.scanManifests, revision.manifests[index]!)))));
}

function reloadBuildCurrent(build: ReloadBuild, revision: ReloadRevision): boolean {
  return reloadSourcesCurrent(build.scanReceipt, build.extension, revision) &&
    build.scanInventory === revision.inventory && build.resources === revision.resources;
}

async function closeSourceWorkspace(workspace: EditorSourceWorkspace | null): Promise<void> {
  try { await workspace?.rawReader?.close(); } catch (error) { console.warn("source cache cleanup failed", error); }
}

function setReplayIdentity(
  bundle: ProgramBundle,
  fingerprint: string,
  epoch: number,
): void {
  replayIdentityStore.set(bundle, fingerprint, epoch);
}

function clearReplayIdentity(): void {
  replayIdentityStore.clear();
}

function bundlePaths(bundle: ProgramBundle, receipt?: ProviderScanReceipt): string[] {
  if (receipt?.files) return receipt.files.map(({ path }) => path);
  return [
    ...bundle.sources.map(({ path }) => path),
    ...(bundle.hotkeySource ? [bundle.hotkeySource.path] : []),
    ...(bundle.dataFiles ?? []).map(({ path }) => path),
  ];
}

async function scanInventoryFingerprint(
  project: string,
  selection: LoadedExtensionSelection | null,
): Promise<string> {
  const values = [project];
  for (const source of selection?.sources ?? []) {
    if (source.collection) values.push(await digest(encodePacket(source.scanMembers)));
  }
  for (const extension of selection?.extensions ?? []) values.push(extension.scanInventory ?? "");
  return digest(encodePacket(values));
}

async function resourceRevisionForSelection(
  provider: FileProvider,
  selection: LoadedExtensionSelection | null,
  options: ProviderRequestOptions,
  baseResources?: string,
): Promise<string> {
  const resources = [baseResources ?? await providerResourceRevision(provider, options)];
  for (const extension of selection?.extensions ?? []) {
    resources.push(await providerResourceRevision(extension.provider, options));
  }
  return digest(encodePacket(resources));
}

async function initializeHotReloadWatch(
  watch: ReloadWatch,
  activeRuntime: RuntimeController,
  epoch: number,
  baseline: ReloadRevision | null = null,
): Promise<void> {
  if (watch !== activeGame?.watch || !isCurrentRuntime(activeRuntime, epoch)) return;
  try {
    const revision = baseline ?? await watch.revision();
    if (watch !== activeGame?.watch || !isCurrentRuntime(activeRuntime, epoch)) return;
    watch.acceptResources(revision);
    reloadRevision = revision;
    rejectedReload = null;
  } catch (error) {
    if (watch !== activeGame?.watch || !isCurrentRuntime(activeRuntime, epoch)) return;
    setNotice(`Hot reload watch unavailable: ${error instanceof Error ? error.message : String(error)}`);
  }
  if (watch !== activeGame?.watch || !isCurrentRuntime(activeRuntime, epoch)) return;
  if (hotReloadToggle) hotReloadToggle.disabled = reloadBusy;
  updateHotReloadWatch();
}

function updateHotReloadWatch(): void {
  if (!hotReloadSetting?.checked) cancelReloadCheck();
  hotReloadToggle?.classList.toggle("active", hotReloadSetting?.checked ?? false);
  if (hotReloadToggle) {
    hotReloadToggle.textContent = `Hot Reload: ${hotReloadSetting?.checked ? "On" : "Off"}`;
  }
  if (reloadTimer !== null) {
    clearTimeout(reloadTimer);
    reloadTimer = null;
  }
  if (hotReloadSetting?.checked && activeGame?.watch) scheduleHotReloadCheck();
}

function scheduleHotReloadCheck(): void {
  if (reloadTimer !== null || !hotReloadSetting?.checked || !activeGame?.watch) return;
  const seconds = Number(hotReloadPoll?.value ?? 5);
  const delay = Number.isFinite(seconds) ? Math.max(1, Math.min(120, seconds)) * 1_000 : 5_000;
  reloadTimer = window.setTimeout(() => {
    reloadTimer = null;
    void checkHotReload();
  }, delay);
}

function stopHotReloadWatch(): void {
  cancelReloadCheck();
  if (reloadTimer !== null) clearTimeout(reloadTimer);
  reloadTimer = null;
  reloadRevision = null;
  rejectedReload = null;
  invalidateReloadBusy();
  if (hotReloadToggle) hotReloadToggle.hidden = true;
}

async function checkHotReload(): Promise<void> {
  const game = activeGame;
  const watch = game?.watch;
  if (!game || !watch || reloadInProgress() || reloadController) return;
  if (replaySession.busy) {
    scheduleHotReloadCheck();
    return;
  }
  const controller = new AbortController();
  reloadController = controller;
  try {
    await coordinateSessionOperation(game.runtime, () => reloadProject(game, watch, controller.signal));
  } finally {
    if (reloadController === controller) {
      reloadController = null;
      scheduleHotReloadCheck();
    }
  }
}

async function reloadProject(game: ActiveGameRecord, watch: ReloadWatch, signal: AbortSignal): Promise<void> {
  const { runtime, runtimeEpoch: epoch } = game;
  const current = () => !signal.aborted && game.current() && game.watch === watch && projectSelection?.epoch !== launchEpoch;
  const presentable = () => current() && app?.classList.contains("loading") !== true;
  const ready = () => presentable() && reloadReady(runtime);
  if (!ready()) return;

  let observedRevision: ReloadRevision;
  reloadProgressStatusRevision = null;
  try {
    const resourceSeconds = localResourcePoll?.valueAsNumber || 30;
    const resourceDelay = Math.max(1, Math.min(600, resourceSeconds)) * 1_000;
    observedRevision = await watch.revision({ signal }, undefined, resourceDelay);
  } catch (error) {
    if (presentable()) reportReloadFailure(error, null, true);
    return;
  }
  if (!ready()) return;
  if (reloadRevision && sameReloadRevision(observedRevision, reloadRevision)) return;
  if (rejectedReload && sameReloadRevision(observedRevision, rejectedReload.revision) &&
    (rejectedReload.input === undefined || rejectedReload.input === activeInput)) return;
  rejectedReload = null;

  const resourcesOnly = observedRevision.source === reloadRevision?.source &&
    observedRevision.inventory === reloadRevision.inventory && watch.resourcesChanged(observedRevision);
  const transaction = new HotReloadTransaction();
  const busyToken = beginReloadBusy();
  let restartRolling = false;
  let candidateWorkspace: EditorSourceWorkspace | null = null;
  let failure: { error: unknown } | undefined;
  try {
    setStatus(resourcesOnly ? "Hot reload: reloading resources" : "Hot reload: compiling changes");
    reloadProgressStatusRevision = statusRevision;
    const stable = resourcesOnly ? null : await rebuildStable(watch, current, signal);
    if (!resourcesOnly && !stable) return;
    const build = stable?.build;
    const revision = stable?.revision ?? observedRevision;
    if (build) {
      candidateWorkspace = build.workspace;
      if (!current()) return;
      build.bundle.debugMode ??= debugMode?.checked ?? false;
    }

    const resourcesChanged = watch.resourcesChanged(revision);
    const observed = await watch.captureResources(revision, { signal });
    if (!current()) return;
    if (resourcesChanged) {
      const prepared = await transaction.prepareResources(game.adapter, observed, signal);
      if (!prepared || !current()) return;
    }
    const verified = await watch.revision({ signal }, build);
    if (!current() || !sameReloadRevision(revision, verified)) return;
    const resources = await watch.captureResources(verified, { signal });
    if (!current() || observed.revision !== resources.revision || !transaction.resourcesCurrent()) return;
    const selection = build?.extension ?? watch.selectedExtension();
    const summary = selection && activeSummary
      ? summarizeExtensions(selection, build?.report ?? activeSummary.report, verified)
      : null;
    if (summary && activeSummary) {
      const previous = new Set([...extensionWarnings(activeSummary), ...activeSummary.report.overlaps ?? []]);
      if ([...extensionWarnings(summary), ...summary.report.overlaps ?? []].some(message => !previous.has(message))) {
        rememberSummary(summary);
        throw new ExtensionSelectionChangedError("new extension warnings require review");
      }
    }
    const candidate = build ? editor.prepareExternalReload(build.bundle) : editor.activeBundle();
    const fingerprint = await watch.fingerprint(candidate, { signal }, resources);
    if (!current()) return;
    if (!build) {
      const conflicts = await reloadRecordingConflicts(watch, game.memoryOverlay, candidate, resources, fingerprint, signal);
      if (!current() || !transaction.commitResources()) return;
      viewport?.sync(true);
      renderConsole();
      watch.acceptResources(revision);
      activeSummary = summary;
      rememberSummary(summary);
      replayFingerprint = fingerprint;
      setReplayIdentity(candidate, fingerprint, epoch);
      if (conflicts.changed) invalidateRollingPreparation();
      if (conflicts.rolling) rollingReplayRecorder.cancel();
      if (conflicts.manual) {
        replayRecorder.cancel();
        editor.resetReplayControls("Replay recorder reset after resource reload.");
      }
      restartRolling = true;
      reloadRevision = revision;
      if (presentable() && statusRevision === reloadProgressStatusRevision) setStatus("Resources reloaded");
      return;
    }

    const nextQuickScope = await quickContinuationScope(candidate, build.extension);
    if (!current()) return;
    reloadTransaction = { runtime, epoch };
    updateInputAvailability();
    const diagnostics = await transaction.apply(runtime, candidate, current);
    if (!diagnostics || !game.current()) return;
    if (resourcesChanged) {
      viewport?.sync(true);
      renderConsole();
    }
    watch.accept(build, revision);
    activeSummary = summary;
    rememberSummary(summary);
    game.setProject(build.project);
    replayFingerprint = fingerprint;
    invalidateActiveReplay();
    restartRolling = true;
    if (!extensionPendingReselect) {
      extensionManifests = manifestsOf(build.extension);
      updateExtensionLabel();
    }
    reloadRevision = revision;
    candidateWorkspace = null;
    applyConsoleDisplay(runtimeConsoleDisplay(runtime));
    viewport?.sync();
    await editor.acceptExternalReload(candidate, build.workspace, diagnostics);
    if (!game.current()) return;
    game.setQuickScope(nextQuickScope);
    setReplayIdentity(candidate, fingerprint, epoch);
    editor.resetReplayControls("Replay recorder reset after hot reload.");
    if (presentable() && statusRevision === reloadProgressStatusRevision) setStatus("Hot reload applied");
  } catch (error) {
    failure = { error };
  } finally {
    let faulted = transaction.accepted && failure !== undefined;
    try {
      await transaction.rollback(async () => {
        if (!game.current()) return;
        applyConsoleDisplay(runtimeConsoleDisplay(runtime));
        await syncRuntimeHostVariables(runtime);
      });
    } catch (error) {
      faulted = true;
      failure = { error: failure ? new AggregateError([failure.error, error], "hot reload rollback failed") : error };
    }
    try {
      if (failure) {
        if (faulted) {
          if (game.current()) failRuntimeReloadRollback(runtime, failure.error);
        } else if (current()) {
          // The next poll still scans the live project, which can have fewer files than the rejected build.
          reportReloadFailure(failure.error, observedRevision, presentable());
        }
      }
    } finally {
      await closeSourceWorkspace(candidateWorkspace);
      try {
        await transaction.resume();
      } finally {
        if (reloadTransaction?.runtime === runtime && reloadTransaction.epoch === epoch) {
          reloadTransaction = null;
          updateInputAvailability();
        }
      }
    }
    if (!faulted && game.current() &&
      projectSelection?.epoch !== launchEpoch && app?.classList.contains("loading") !== true &&
      reloadProgressStatusRevision !== null && statusRevision === reloadProgressStatusRevision) {
      const state = runtimeState(runtime);
      setStatus(state === "waitingInput" ? "Waiting input" : state === "halted" ? "Stopped" : "Running");
    }
    reloadProgressStatusRevision = null;
    if (current()) finishReloadBusy(busyToken);
    if (!faulted && game.current()) editor.reloadSettled();
    if (restartRolling && game.current()) {
      void ensureRollingReplay(runtime, epoch).catch(() => {
        if (game.current()) rollingReplayRecorder.cancel();
      });
    }
  }
}

async function reloadRecordingConflicts(
  watch: ReloadWatch,
  overlay: MemoryWriteOverlay,
  bundle: ProgramBundle,
  resources: ResourceInventory,
  fingerprint: string,
  signal: AbortSignal,
): Promise<{ changed: boolean; manual: boolean; rolling: boolean }> {
  const fingerprintChanged = fingerprint !== replayFingerprint;
  const conflictsWithRecording = (recorder: ReplayRecorder): boolean => {
    if (!fingerprintChanged || !recorder.recording) return false;
    const recorded = recorder.resourceMask;
    return !recorded || !replayFingerprint || !replayResourceInventoriesMatch(
      watch.resourceInventory(replayFingerprint),
      resources,
      { shadows: overlay.files, deleted: overlay.deleted },
      recorded,
    );
  };
  let manual = conflictsWithRecording(replayRecorder);
  let rolling = conflictsWithRecording(rollingReplayRecorder);
  if (manual || rolling) {
    const effective = await projectResourceOverlayInventory(resources, overlay, signal)
      .then(inventory => runtimeResourceFingerprint(bundle, watch.selectedExtension(), inventory))
      .catch(() => null);
    manual &&= effective !== replayRecorder.fingerprint;
    rolling &&= effective !== rollingReplayRecorder.fingerprint;
  }
  return { changed: fingerprintChanged, manual, rolling };
}

function reportReloadFailure(failure: unknown, revision: ReloadRevision | null, presentable: boolean): void {
  if (revision && (failure instanceof RuntimeReloadError || failure instanceof RuntimeCompileError ||
    failure instanceof ExtensionSelectionChangedError || failure instanceof ExtensionPatchError || failure instanceof ExtensionConfigurationError)) {
    rejectedReload = {
      revision,
      ...(failure instanceof RuntimeReloadError && failure.issues.length === 0 ? { input: activeInput } : {}),
    };
  }
  if (!presentable) return;
  const message = failure instanceof Error ? failure.message : String(failure);
  let notice = `Hot reload failed: ${message}`;
  if (failure instanceof ExtensionSelectionChangedError) {
    notice = `Hot reload requires project reselect: ${failure.message}`;
  } else if (failure instanceof RuntimeReloadError) {
    const details = failure.issues.map(({ kind, current, candidate }) =>
      `${kind}${current ? ` ${current}` : ""}${candidate ? ` → ${candidate}` : ""}`,
    ).join("; ");
    notice = `Hot reload requires restart: ${message}${details ? ` (${details})` : ""}`;
  }
  setNotice(notice, statusRevision !== reloadProgressStatusRevision);
}

function cancelReloadCheck(): void {
  reloadController?.abort();
  invalidateReloadBusy();
}

function reloadReady(runtime: RuntimeController): boolean {
  if (inputMacro !== null || systemInputBusy || projectSwitcherOpen || projectSwitcherResuming() || quickUi.busy() || reloadInProgress() || replaySession.busy) return false;
  const state = runtimeState(runtime);
  return state === "waitingInput" || state === "halted";
}

function setReloadBusy(value: boolean): void {
  reloadBusy = value;
  if (hotReloadToggle) hotReloadToggle.disabled = value;
  updateInputAvailability();
}

function beginReloadBusy(): number {
  const token = ++reloadBusyToken;
  setReloadBusy(true);
  return token;
}

function finishReloadBusy(token: number): void {
  if (reloadBusyToken !== token) return;
  setReloadBusy(false);
}

function invalidateReloadBusy(): void {
  ++reloadBusyToken;
  setReloadBusy(false);
}

function setProjectLoading(value: boolean, epoch = launchEpoch): void {
  if (!value && loadingEpoch !== 0 && loadingEpoch !== epoch) return;
  recentSelections.setLoading(value);
  zipButton.disabled = value;
  if (loadingFinishFrame !== null) {
    cancelAnimationFrame(loadingFinishFrame);
    loadingFinishFrame = null;
  }
  if (value) {
    loadingEpoch = epoch;
    loadingRuntime = null;
  } else {
    loadingEpoch = 0;
    loadingRuntime = null;
  }
  app?.classList.toggle("loading", value);
  clearLocalSources.disabled = value;
  if (value) clearLocalSources.textContent = "Clear";
  app?.setAttribute("aria-busy", String(value));
  quickUi.updateButtons();
  for (const control of [
    manageSelected,
    installedExtensions,
    reviewExtensions,
    lastReportButton,
    selectExtension,
    applyExtensionUrl,
    clearExtension,
    extensionUrl,
    extensionUrlMode,
  ]) {
    if (control) control.disabled = value;
  }
  updateInputAvailability();
}

function bindProjectLoading(activeRuntime: RuntimeController, epoch: number): void {
  if (!app?.classList.contains("loading") || epoch !== loadingEpoch) return;
  loadingRuntime = activeRuntime;
}

function finishProjectLoading(activeRuntime: RuntimeController, epoch: number): void {
  if (
    !app?.classList.contains("loading") ||
    loadingFinishFrame !== null ||
    loadingRuntime !== activeRuntime ||
    loadingEpoch !== epoch
  )
    return;
  loadingFinishFrame = requestAnimationFrame(() => {
    loadingFinishFrame = null;
    if (
      app?.classList.contains("loading") &&
      loadingRuntime === activeRuntime &&
      loadingEpoch === epoch &&
      currentRuntime() === activeRuntime &&
      currentRuntimeEpoch() === epoch
    )
      setProjectLoading(false);
  });
}

async function restartSelectedProject(): Promise<void> {
  const source = activeGame?.source;
  if (!source) throw new Error("Project restart is unavailable");
  const epoch = beginProjectSelection();
  try { await openProvider(source.provider, epoch, { projectName: source.name, freshOverlay: true }); }
  finally { await finishProjectSelection(epoch); }
}

function beginProjectSelection(picking = false): number {
  invalidateRollingPreparation();
  cancelReloadCheck();
  runtimeExit = null;
  cancelPendingMapInput();
  cancelInputMacro({ waitForBoundary: false });
  cancelProjectScan();
  projectSelection?.cancel("Project selection superseded");
  extensionSelection?.cancel("Project selection changed");
  extensionSelection = null;
  ++extensionEpoch;
  const epoch = ++launchEpoch;
  projectSelection = new ProjectSelectionLease(epoch, currentRuntime(), projectSelection);
  if (!picking && projectSwitcherOpen) setProjectSwitcherOpen(false);
  clearInputExpiryTimer();
  inputCountdown.capture();
  inputCountdown.dispose();
  editor.setInteractionBlocked(true);
  sourceReloadBusy = false;
  quickUi.invalidateBusy();
  invalidateReloadBusy();
  replaySession.reset();
  updateInputAvailability();
  return epoch;
}

async function finishProjectSelection(epoch: number): Promise<void> {
  if (projectSelection?.epoch !== epoch || epoch !== launchEpoch) return;
  const selection = projectSelection;
  if (selection.owner === currentRuntime()) {
    try {
      await selection.takePause(currentRuntime())?.resume();
    } catch (error) {
      if (projectSelection?.epoch !== epoch || epoch !== launchEpoch) return;
      reportProjectSelectionError(error);
    }
  }
  if (projectSelection?.epoch !== epoch || epoch !== launchEpoch) return;
  selection.cancel("Project selection finished");
  projectSelection = null;
  editor.setInteractionBlocked(false);
  quickUi.updateButtons();
  updateInputAvailability();
  inputCountdown.schedule();
  if (!inputExpiryElapsed && activeInput && activeGame) {
    const runtime = activeGame.runtime;
    if (runtimeState(runtime) === "waitingInput") {
      scheduleInputExpiry(runtime, activeInput, true);
    }
  }
  scheduleHotReloadCheck();
  if (runtimeExit) void performRuntimeExit(runtimeExit);
}

function reportProjectSelectionError(error: unknown): void {
  if (error instanceof DOMException && error.name === "AbortError") {
    if (projectSwitcherOpen) resetHomeStatus();
    else if (currentRuntime() === projectSelection?.owner) {
      if (activeInput) setStatus("Waiting input");
      else if (currentRuntime() && runtimeState(currentRuntime()!) === "halted") setStatus("Stopped");
      else if (!activeGame) setStatus("Select a project to start.");
    }
    return;
  }
  const message = error instanceof Error ? error.message : String(error);
  if (currentRuntime() === projectSelection?.owner && activeInput) {
    setNotice(message);
    if (projectSwitcherOpen) homeStatus.textContent = message;
  } else setPickerStatus(message);
}

function beginExtensionSelection(): number {
  cancelProjectScan();
  extensionSelection?.cancel("Extension selection superseded");
  const epoch = ++extensionEpoch;
  extensionSelection = new SelectionOperation(epoch);
  updateInputAvailability();
  return epoch;
}

function finishExtensionSelection(epoch: number): void {
  if (extensionSelection?.epoch !== epoch) return;
  extensionSelection.cancel("Extension selection finished");
  extensionSelection = null;
  updateInputAvailability();
}

function projectOperation(epoch: number): ProjectSelectionLease {
  if (projectSelection?.epoch !== epoch || epoch !== launchEpoch) {
    throw new DOMException("Project selection changed", "AbortError");
  }
  projectSelection.signal.throwIfAborted();
  return projectSelection;
}

async function cancelProjectSelection(): Promise<void> {
  const previous = projectSelection;
  if (!previous || previous.committed) return;
  previous.cancel();
  cancelProjectScan();
  const current = currentRuntime();
  const candidate = current !== previous.owner || current === disposingRuntime ? current : null;
  const epoch = ++launchEpoch;
  projectSelection = new ProjectSelectionLease(epoch, candidate ? null : current, previous);
  if (candidate) {
    resetActiveRuntime(candidate, currentRuntimeEpoch());
    await candidate.dispose().catch(() => undefined);
    if (projectSelection?.epoch === epoch) {
      await activateDesktopProjectMount(null, () => launchEpoch === epoch);
      if (projectSelection?.epoch === epoch) {
        await activateDesktopExtensionMounts([], () => launchEpoch === epoch);
      }
    }
  }
  if (projectSelection?.epoch !== epoch) return;
  setProjectLoading(false, loadingEpoch);
  if (activeGame) leaveProjectPicker();
  else if (projectSelect) projectSelect.hidden = false;
  await finishProjectSelection(epoch);
  if (launchEpoch !== epoch) return;
  setStatus(activeInput ? "Waiting input" : currentRuntime() ? "Stopped" : "Select a project to start.");
  if (!activeGame && globalThis.__BRERA_LAUNCHER__ === true) {
    if (select) { select.hidden = false; select.textContent = "Retry"; }
    if (folderPanel) folderPanel.hidden = false;
    setStatus("Game loading cancelled; retry to load the game");
  }
}

function extensionOperation(epoch: number): SelectionOperation {
  if (extensionSelection?.epoch !== epoch || epoch !== extensionEpoch) {
    throw new DOMException("Extension selection changed", "AbortError");
  }
  extensionSelection.signal.throwIfAborted();
  return extensionSelection;
}

function cancelProjectScan(): void {
  projectSelection?.cancel("Project selection changed");
  projectScanController?.abort(new DOMException("Project selection changed", "AbortError"));
  projectScanController = null;
  if (status) delete status.dataset.scanProgress;
}

interface OpenProjectOptions {
  onReady?: () => Promise<void>;
  projectName?: string;
  selectedOverride?: readonly ExtensionSource[] | undefined;
  freshOverlay?: boolean;
  automaticPackages?: LaunchSource["packages"];
}

async function openProvider(provider: FileProvider, epoch: number, options: OpenProjectOptions = {}): Promise<void> {
  const { onReady, projectName = projectFolderName(provider), selectedOverride, freshOverlay = false, automaticPackages } = options;
  if (epoch !== launchEpoch) return;
  await settingsReady;
  if (epoch !== launchEpoch) return;
  const operation = projectOperation(epoch);
  if (operation.owner === currentRuntime()) {
    await operation.wait(operation.ready);
    if (epoch !== launchEpoch) return;
  }
  const timing = launchTimings?.checked ? new LaunchTiming(provider.kind, operation.startedAt) : undefined;
  showLaunchTiming();
  const selectedExtensionEpoch = extensionEpoch;
  const selectedDesktopPageGeneration = desktopPage.generation;
  const external = (selectedOverride ?? extensionSources).filter(source => !source.automatic);
  const mounts = extensionMounts(external);
  const selectionCurrent = () =>
    !operation.signal.aborted &&
    epoch === launchEpoch &&
    selectedDesktopPageGeneration === desktopPage.generation &&
    selectedExtensionEpoch === extensionEpoch;
  const assertSelectionCurrent = () => {
    if (!selectionCurrent()) throw new DOMException("Extension selection changed", "AbortError");
  };
  for (const mount of mounts) retainDesktopExtensionMount(mount);
  const scanController = new AbortController();
  const cancelScan = () => scanController.abort(operation.signal.reason);
  operation.signal.addEventListener("abort", cancelScan, { once: true });
  projectScanController?.abort(new DOMException("Project scan superseded", "AbortError"));
  projectScanController = scanController;
  const localReads = timing?.localReads ?? new LocalReadTiming();
  const localSources = new LocalSourceCache(scanController.signal);
  const scan = createScanStatus(scanController.signal, selectionCurrent, (fields, progress) => {
    setStatus(fields);
    if (status) status.dataset.scanProgress = JSON.stringify(progress);
    if (timing) showLaunchTiming(timing, fields.filter(Boolean).join(" · "));
  }, localReads);
  const scanOptions: ProjectScanOptions = {
    signal: scanController.signal,
    localSources,
    onProgress: scan.update,
    onLocalRead: localReads.record,
  };
  const localResources = { files: new WeakMap(), record: timing?.resourceReads.record };
  const verification = (): RevisionOptions => ({ ...scan.verification(), localSources, localResources });
  if (projectSelect) projectSelect.hidden = true;
  setProjectLoading(true);
  let pendingWorkspace: EditorSourceWorkspace | null = null;
  try {
    provider.invalidate?.();
    let sources = await operation.wait(projectExtensionSources(provider, external, scanController.signal, automaticPackages));
    assertSelectionCurrent();
    for (let attempt = 0; attempt < PROJECT_STABLE_SELECTION_ATTEMPTS && selectionCurrent(); attempt += 1) {
      await closeSourceWorkspace(pendingWorkspace);
      pendingWorkspace = null;
      await operation.wait(operation.ready);
      if (epoch !== launchEpoch) return;
      while (!operation.canReplace()) {
        await operation.wait(operation.ready);
        if (epoch !== launchEpoch) return;
      }
      const replacementRevision = operation.replacementRevision;
      const sourceRevision = persistentSourceRevision;
      provider.invalidate?.();
      for (const source of sources) source.root.invalidate?.();
      const resourceScan = timing?.start("Resource scan");
      const baseResources = await providerResourceRevision(provider, verification());
      resourceScan?.();
      const sourceScan = timing?.start("Source scan");
      const scannedProject = await scanProviderBundleSnapshot(provider, scanOptions);
      sourceScan?.(scannedProject.receipt.kind === "artifact"
        ? (scannedProject.receipt.path.endsWith(".msgpack") ? "pack" : "index")
        : "files");
      const project = scannedProject.bundle;
      assertSelectionCurrent();
      if (sourceRevision !== persistentSourceRevision) continue;
      if (!project.sources.length) throw new Error("No ERB or ERH sources found");
      let loadedExtension: LoadedExtensionSelection | null;
      try {
        loadedExtension = await loadExtensionSources(sources, scanOptions);
        if (loadedExtension) assertExtensionTargets(manifestsOf(loadedExtension), project, projectName);
      } catch (error) {
        assertSelectionCurrent();
        if (!(error instanceof ExtensionConfigurationError)) throw error;
        scan.stop();
        const revised = await manageExtensions(sources, scanController.signal,
          manifests => assertExtensionTargets(manifests, project, projectName), error.message);
        assertSelectionCurrent();
        if (!revised) throw error;
        sources = revised.sources;
        continue;
      }
      assertSelectionCurrent();
      if (sourceRevision !== persistentSourceRevision) continue;
      const resourcesBeforeScan = await resourceRevisionForSelection(provider, loadedExtension, verification(), baseResources);
      const watch = createReloadWatch(provider, project, scannedProject.receipt, loadedExtension, projectName, sources);
      const verify = timing?.start("Revision check");
      const baseline = await abortable(watch.revision(verification()), scanController.signal);
      scan.stop();
      verify?.(`${baseline.projectResources.files.length} resources`);
      showLaunchTiming(timing);
      assertSelectionCurrent();
      const sourcesCurrent = reloadSourcesCurrent(scannedProject.receipt, loadedExtension, baseline);
      const scannedInventory = await scanInventoryFingerprint(scannedProject.inventory, loadedExtension);
      let stable: ReloadBuild;
      let acceptedRevision = baseline;
      if (
        sourcesCurrent &&
        resourcesBeforeScan === baseline.resources &&
        baseline.inventory === scannedInventory
      ) {
        const { workspace, bundle, report } = await sourceWorkspace(provider, project, loadedExtension, debugMode?.checked ?? false, scanController.signal);
        pendingWorkspace = workspace;
        stable = {
          project,
          report,
          bundle,
          workspace,
          extension: loadedExtension,
          scanReceipt: scannedProject.receipt,
          scanInventory: scannedInventory,
          resources: resourcesBeforeScan,
        };
      } else {
        stable = await watch.rebuild(scanOptions);
        pendingWorkspace = stable.workspace;
        assertSelectionCurrent();
        acceptedRevision = await abortable(watch.revision(verification(), stable), scanController.signal);
        scan.stop();
        assertSelectionCurrent();
        if (!reloadBuildCurrent(stable, acceptedRevision)) continue;
      }
      const summary = stable.extension
        ? summarizeExtensions(stable.extension, stable.report, acceptedRevision)
        : null;
      if (summary && (reviewExtensions?.checked || extensionWarnings(summary).length || summary.report.overlaps?.length)) {
        rememberSummary(summary);
        setStatus("Review extensions");
        if (!await showExtensionReport(summary, scanController.signal)) {
          assertSelectionCurrent();
          throw new Error("Extension review cancelled");
        }
        assertSelectionCurrent();
        const checked = await watch.revision(verification(), stable);
        scan.stop();
        assertSelectionCurrent();
        if (!sameReloadRevision(checked, acceptedRevision)) throw new Error("Project changed during review. Select it again.");
      }
      await localSources.save();
      assertSelectionCurrent();
      watch.accept(stable, acceptedRevision);
      const hostProvider = extensionProvider(provider, stable.extension);
      watch.setFingerprintProvider(hostProvider);
      let stale = false;
      await coordinateSessionOperation(operation.owner, async () => {
        assertSelectionCurrent();
        if (sourceRevision !== persistentSourceRevision) {
          stale = true;
          return;
        }
        timing?.mark("Admitted");
        const game = await launch(
          hostProvider,
          stable.bundle,
          stable.workspace,
          watch,
          epoch,
          replacementRevision,
          stable.extension,
          async () => {
            assertSelectionCurrent();
            await activateDesktopExtensionMounts(extensionMounts(sources), selectionCurrent);
            assertSelectionCurrent();
            await onReady?.();
          },
          acceptedRevision,
          stable.project,
          projectName,
          provider,
          freshOverlay,
          timing,
        );
        if (!game && operation.replacementRevision !== replacementRevision) {
          stale = true;
          return;
        }
        if (game) {
          assertSelectionCurrent();
          const previousMounts = extensionMounts(extensionSources);
          const previousProject = chosenProject;
          setChosenProject(null);
          extensionSources = sources;
          extensionManifests = manifestsOf(stable.extension);
          activeSummary = summary;
          rememberSummary(summary);
          extensionPendingReselect = false;
          updateExtensionLabel();
          const loaded = stable.extension?.sources ?? [];
          game.setSource({
            provider,
            name: projectName,
            extensions: sources.filter(source => !source.automatic).map(source => {
              const packages = launchPackages(loaded.find(entry => entry.root.identity === source.root.identity));
              return { ...source, overrides: packageOverrides(packages), frozen: true };
            }),
            automaticPackages: launchPackages(loaded.find(source => source.automatic)),
          });
          const warning = provider.identity === globalThis.__BRERA_NATIVE_ROOT_ID__ && globalThis.__BRERA_NATIVE_ROOT_WARNING__;
          if (warning && status?.dataset.fault === undefined) setNotice(warning, true);
          pendingWorkspace = null;
          await discardReopenedSource(previousProject).catch(reportProjectSelectionError);
          await Promise.all(previousMounts.map(mount => releaseUnusedDesktopExtensionMount(mount, selectionCurrent)));
        }
      });
      assertSelectionCurrent();
      if (!stale) {
        const remembered = rememberedSources.get(provider);
        if (remembered) void recentSelections.history.rememberLaunch(remembered, launchSources(stable.extension));
        return;
      }
    }
    if (epoch === launchEpoch && selectionCurrent()) {
      throw new Error("project changed while loading; reselect the project");
    }
  } catch (error) {
    if (epoch === launchEpoch) {
      timing?.mark("Launch failed");
      showLaunchTiming(timing);
      setProjectLoading(false);
      if (activeGame && (chosenProject || external.length)) setProjectSwitcherOpen(true);
      else if (projectSelect) projectSelect.hidden = activeGame !== null && currentRuntime() === projectSelection?.owner;
    }
    throw error;
  } finally {
    scan.stop();
    operation.signal.removeEventListener("abort", cancelScan);
    await closeSourceWorkspace(pendingWorkspace);
    if (projectScanController === scanController) projectScanController = null;
    scanController.abort(new DOMException("Project preparation finished", "AbortError"));
    await Promise.all(mounts.map(mount => releaseInFlightDesktopExtensionMount(mount, () => epoch === launchEpoch)));
  }
}

function desktopBridge(): {
  readonly nonce: string;
  readonly pick: NonNullable<typeof globalThis.breraDesktopPickDirectory>;
  readonly release: NonNullable<typeof globalThis.breraDesktopReleaseMount>;
} {
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const pick = globalThis.breraDesktopPickDirectory;
  const release = globalThis.breraDesktopReleaseMount;
  if (!nonce || !pick || !release) {
    throw new Error("Desktop directory bridge is unavailable");
  }
  return { nonce, pick, release };
}

async function pickDesktopDirectory(
  kind: "project" | "extension",
): Promise<BreraDesktopDirectory | null> {
  await desktopPage.ensure();
  const { nonce, pick } = desktopBridge();
  return receiveDesktopMount(pick(kind, nonce, desktopPage.id));
}

async function receiveDesktopMount<T extends BreraDesktopDirectory | null>(result: Promise<T>): Promise<T> {
  const pageId = desktopPage.id;
  const pageGeneration = desktopPage.generation;
  const mount = await result;
  if (mount === null) return mount;
  if (pageGeneration !== desktopPage.generation || pageId !== desktopPage.id) {
    const { release, nonce } = desktopBridge();
    await release(mount.mountId, nonce).catch(() => undefined);
    throw new DOMException("Desktop page session changed", "AbortError");
  }
  if (
    !mount ||
    typeof mount.mountId !== "string" ||
    !mount.mountId ||
    typeof mount.url !== "string" ||
    !mount.url ||
    typeof mount.name !== "string" ||
    (mount.aliases !== undefined && (!Array.isArray(mount.aliases) || mount.aliases.some((alias) => typeof alias !== "string" || alias.length > 128))) ||
    (mount.ambiguousAliases !== undefined && (!Array.isArray(mount.ambiguousAliases) || mount.ambiguousAliases.some((alias) => typeof alias !== "string" || alias.length > 128))) ||
    (mount.canonicalIdentity !== undefined && (typeof mount.canonicalIdentity !== "string" || mount.canonicalIdentity.length > 128)) ||
    (mount.warning !== undefined && typeof mount.warning !== "string")
  ) {
    throw new Error("Desktop directory picker returned an invalid mount");
  }
  desktopKnownMounts.set(mount.mountId, mount);
  desktopMountGenerations.set(mount, desktopPage.generation);
  return mount;
}

function showDirectoryWarnings(...mounts: (BreraDesktopDirectory | null | undefined)[]): void {
  if (status?.dataset.fault !== undefined) return;
  const warnings = [...new Set(mounts.flatMap((mount) => mount?.warning ? [mount.warning] : []))];
  if (!warnings.length) return;
  if (projectSwitcherOpen) homeStatus.textContent = warnings.join(" ");
  else setNotice(warnings.join(" "), true);
}

async function releaseDesktopMount(mount: BreraDesktopDirectory): Promise<void> {
  if (desktopMountGenerations.get(mount) !== desktopPage.generation) {
    if (desktopKnownMounts.get(mount.mountId) === mount) desktopKnownMounts.delete(mount.mountId);
    return;
  }
  const { nonce, release } = desktopBridge();
  await release(mount.mountId, nonce);
  if (desktopKnownMounts.get(mount.mountId) === mount) desktopKnownMounts.delete(mount.mountId);
}

function desktopMountCurrent(mount: BreraDesktopDirectory): boolean {
  return desktopMountGenerations.get(mount) === desktopPage.generation;
}

async function discardDesktopMount(
  mount: BreraDesktopDirectory,
  reportError = true,
  current: () => boolean = () => true,
): Promise<void> {
  try {
    await releaseDesktopMount(mount);
  } catch (error) {
    if (reportError && current())
      setStatus(
        `Unable to release desktop directory: ${error instanceof Error ? error.message : String(error)}`,
      );
    throw error;
  }
}

function retainDesktopExtensionMount(mount: BreraDesktopDirectory | null): void {
  if (!mount) return;
  desktopInFlightExtensionMounts.set(
    mount.mountId,
    (desktopInFlightExtensionMounts.get(mount.mountId) ?? 0) + 1,
  );
}

async function releaseInFlightDesktopExtensionMount(
  mount: BreraDesktopDirectory | null,
  current: () => boolean = () => true,
): Promise<void> {
  if (!mount) return;
  const count = desktopInFlightExtensionMounts.get(mount.mountId) ?? 0;
  if (count <= 1) desktopInFlightExtensionMounts.delete(mount.mountId);
  else desktopInFlightExtensionMounts.set(mount.mountId, count - 1);
  await releaseUnusedDesktopExtensionMount(mount, current);
}

function extensionMounts(sources: readonly ExtensionSource[]): BreraDesktopDirectory[] {
  return sources.flatMap(({ root }) => desktopProviderMounts.get(root) ?? []);
}

function desktopExtensionMountInUse(mount: BreraDesktopDirectory): boolean {
  return (
    extensionMounts(extensionSources).includes(mount) ||
    desktopActiveExtensionMounts.includes(mount) ||
    (desktopInFlightExtensionMounts.get(mount.mountId) ?? 0) > 0
  );
}

async function releaseUnusedDesktopExtensionMount(
  mount: BreraDesktopDirectory | null,
  current: () => boolean = () => true,
): Promise<void> {
  if (!mount || !desktopKnownMounts.has(mount.mountId) || desktopExtensionMountInUse(mount)) return;
  try {
    await releaseDesktopMount(mount);
  } catch (error) {
    if (!current()) return;
    setStatus(
      `Unable to release previous extension: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

async function activateDesktopExtensionMounts(
  mounts: readonly BreraDesktopDirectory[],
  current: () => boolean,
): Promise<void> {
  const previous = desktopActiveExtensionMounts;
  desktopActiveExtensionMounts = mounts;
  await Promise.all(previous.map(mount => releaseUnusedDesktopExtensionMount(mount, current)));
}

async function replaceProjectProvider(
  provider: FileProvider,
  mount: BreraDesktopDirectory | null,
  epoch: number,
  selectedOverride?: readonly ExtensionSource[],
  automaticPackages?: BreraRestartContext["automaticPackages"],
): Promise<boolean> {
  let committed = false;
  if (epoch !== launchEpoch) return false;
  setProjectLoading(true);
  await openProvider(provider, epoch, {
    projectName: mount?.name ?? projectFolderName(provider),
    selectedOverride,
    automaticPackages,
    async onReady() {
      if (epoch !== launchEpoch) return;
      await activateDesktopProjectMount(mount, () => epoch === launchEpoch);
      if (epoch === launchEpoch) committed = true;
    },
  });
  if (committed && epoch === launchEpoch) showDirectoryWarnings(mount, ...desktopActiveExtensionMounts);
  return committed;
}

async function activateDesktopProjectMount(
  mount: BreraDesktopDirectory | null,
  current: () => boolean = () => true,
): Promise<void> {
  const previous = desktopProjectMount;
  desktopProjectMount = mount;
  if (!previous || previous.mountId === mount?.mountId || previous.mountId === chosenProject?.mount?.mountId) return;
  try {
    await releaseDesktopMount(previous);
  } catch (error) {
    if (!current()) return;
    setStatus(
      `Unable to release previous project: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

async function selectDesktopProject(operation: ProjectSelectionLease): Promise<ReopenedSource | null> {
  let mount = await pickDesktopDirectory("project");
  if (!mount) return null;
  try {
    operation.signal.throwIfAborted();
    let provider = await createDesktopDirectoryProvider(mount, operation.signal);
    if (!desktopMountCurrent(mount)) throw new DOMException("Desktop page session changed", "AbortError");
    const path = await selectGamePath(provider, operation);
    if (path) {
      const openGame = globalThis.breraDesktopOpenGame;
      if (!openGame) throw new Error("Desktop game picker is unavailable");
      const parent = mount;
      mount = await receiveDesktopMount(openGame(desktopBridge().nonce, desktopPage.id, parent.mountId, path));
      await releaseDesktopMount(parent);
      operation.signal.throwIfAborted();
      provider = await createDesktopDirectoryProvider(mount, operation.signal);
    }
    if (!desktopMountCurrent(mount)) throw new DOMException("Desktop page session changed", "AbortError");
    rememberDesktopProvider(provider, mount);
    return { provider, mount };
  } catch (error) {
    await discardDesktopMount(mount, false);
    throw error;
  }
}

function rememberProvider(provider: FileProvider, source: RememberedSource): FileProvider {
  rememberedSources.set(provider, source);
  return provider;
}

async function createDesktopDirectoryProvider(mount: BreraDesktopDirectory, signal: AbortSignal): Promise<FileProvider> {
  const provider = await createUrlProvider(mount.url, mount.identity, signal);
  desktopProviderMounts.set(provider, mount);
  return provider;
}

function rememberDesktopProvider(provider: FileProvider, mount: BreraDesktopDirectory): void {
  if (mount.identity) rememberProvider(provider, { kind: "desktop", name: mount.name, identity: mount.identity });
}

function rememberUrlProvider(provider: FileProvider, value: string): void {
  const url = new URL(value);
  if (!url.pathname.endsWith("/")) url.pathname += "/";
  const identity = new URL(provider.identity || value);
  rememberProvider(provider, { kind: "url", name: projectFolderName(provider) || identity.host, url: url.href });
}

async function requestRememberedAccess(source: RememberedSource): Promise<void> {
  if (source.kind !== "local") return;
  const handle = source.handle as FileSystemDirectoryHandle & {
    requestPermission?(options: { mode: "readwrite" }): Promise<PermissionState>;
  };
  if (!handle.requestPermission) throw new Error(`Choose ${source.name} again; this browser cannot restore folder access.`);
  if (await handle.requestPermission({ mode: "readwrite" }) !== "granted") {
    throw new Error(`Access to ${source.name} was denied. Choose the folder again to grant access.`);
  }
}

interface ReopenedSource {
  provider: FileProvider;
  mount: BreraDesktopDirectory | null;
}

async function reopenSource(source: RememberedSource, kind: "project" | "extension", signal: AbortSignal): Promise<ReopenedSource> {
  let mount: BreraDesktopDirectory | null = null;
  try {
    let provider: FileProvider;
    if (source.kind === "library") {
      if (kind !== "extension") throw new Error("Installed extensions cannot be opened as a game");
      provider = await extensionLibrary();
    } else if (source.kind === "zip") {
      if (kind !== "project") throw new Error("ZIP games cannot be opened as extensions");
      const opened = await openGameZip(source.id, signal);
      const { external } = opened.game;
      if (external) await requestRememberedAccess({ kind: "local", handle: external, name: external.name });
      provider = opened.provider;
      source = { ...source, name: zipGameName(opened.game) };
    } else if (source.kind === "local") provider = new LocalFileProvider(source.handle);
    else if (source.kind === "url") provider = await createUrlProvider(source.url, undefined, signal);
    else {
      if (globalThis.__BRERA_DESKTOP__ !== true || !globalThis.breraDesktopReopenDirectory) {
        throw new Error("This desktop build cannot reopen remembered folders. Choose the folder again.");
      }
      await desktopPage.ensure();
      const { nonce } = desktopBridge();
      mount = await receiveDesktopMount(globalThis.breraDesktopReopenDirectory(kind, nonce, desktopPage.id, source.identity));
      if (mount.identity !== source.identity) throw new Error("Remembered directory identity changed; choose the folder again.");
      provider = await createDesktopDirectoryProvider(mount, signal);
      if (!desktopMountCurrent(mount)) {
        await discardDesktopMount(mount, false);
        throw new DOMException("Desktop page session changed", "AbortError");
      }
    }
    return { provider: rememberProvider(provider, source), mount };
  } catch (error) {
    if (mount) await discardDesktopMount(mount, false);
    throw error;
  }
}

async function discardReopenedSource(source: ReopenedSource | null): Promise<void> {
  const mount = source?.mount;
  if (!mount || !desktopKnownMounts.has(mount.mountId) ||
    desktopProjectMount?.mountId === mount.mountId || chosenProject?.mount?.mountId === mount.mountId || desktopExtensionMountInUse(mount)) return;
  await discardDesktopMount(mount, false);
}

async function reopenExtensionSources(
  entries: readonly LaunchSource[], opened: ReopenedSource[], operation: ProjectSelectionLease,
): Promise<ExtensionSource[]> {
  const sources: ExtensionSource[] = [];
  for (const { packages, ...entry } of entries) {
    operation.signal.throwIfAborted();
    const source = await reopenSource(entry, "extension", operation.signal);
    opened.push(source);
    operation.signal.throwIfAborted();
    const label = sourceLabel(entry);
    if (!packages) {
      sources.push(await operation.wait(configuredSource(source.provider, operation.signal, label)));
      continue;
    }
    const available = await discoverExtensionPackages(source.provider, { signal: operation.signal });
    const overrides = new Map<string, ExtensionOverride>(available.map(pkg => [pkg.packagePath, { enabled: false }]));
    for (const pkg of packages) {
      if (!overrides.has(pkg.path)) throw new Error(`Missing extension: ${pkg.name}. Review the extension selection.`);
      overrides.set(pkg.path, { id: pkg.id, enabled: true, priority: pkg.priority });
    }
    sources.push({ root: source.provider, overrides, frozen: true, ...(label ? { label } : {}) });
  }
  return sources;
}

function selectRecentProject(source: RememberedSource): Promise<void> {
  return chooseProject(async operation => {
    setProjectLoading(true, operation.epoch);
    setPickerStatus(`Selecting ${source.name}...`);
    await operation.wait(requestRememberedAccess(source));
    return reopenSource(source, "project", operation.signal);
  });
}

async function reopenLaunch(entry: Pick<RecentLaunch, "project" | "extensions">, restarting = false, automaticPackages?: BreraRestartContext["automaticPackages"]): Promise<void> {
  if (!restarting) restartedWithoutInput = false;
  const epoch = beginProjectSelection();
  const selectedExtensionEpoch = extensionEpoch;
  let projectSource: ReopenedSource | null = null;
  const reopened: ReopenedSource[] = [];
  const current = () => epoch === launchEpoch && selectedExtensionEpoch === extensionEpoch;
  setProjectLoading(true);
  setStatus(`Reopening ${entry.project.name}...`);
  try {
    await Promise.all([entry.project, ...entry.extensions].map(requestRememberedAccess));
    if (!current()) return;
    const operation = projectOperation(epoch);
    projectSource = await reopenSource(entry.project, "project", operation.signal);
    if (!current()) return;
    const sources = await reopenExtensionSources(entry.extensions, reopened, operation);
    if (!current()) return;
    const committed = await replaceProjectProvider(projectSource.provider, projectSource.mount, epoch, sources, automaticPackages);
    if (committed && current()) {
      for (const source of entry.extensions) void recentSelections.history.rememberExtension(source);
    }
  } catch (error) {
    if (current()) {
      if (activeGame) setProjectSwitcherOpen(true);
      else if (projectSelect) projectSelect.hidden = false;
      reportProjectSelectionError(error);
    }
  } finally {
    if (epoch === launchEpoch && !activeGame && projectSource?.mount &&
      projectSource.mount.mountId === desktopProjectMount?.mountId) desktopProjectMount = null;
    for (const source of [projectSource, ...reopened]) {
      try { await discardReopenedSource(source); }
      catch (error) { if (current()) reportProjectSelectionError(error); }
    }
    if (epoch === launchEpoch && currentRuntime() === projectSelection?.owner) setProjectLoading(false, epoch);
    await finishProjectSelection(epoch);
  }
}

async function reopenExtension(source: RememberedSource): Promise<void> {
  const epoch = beginExtensionSelection();
  let reopened: ReopenedSource | null = null;
  const report = (error: unknown) => {
    if (epoch !== extensionEpoch) return;
    const message = error instanceof Error ? error.message : String(error);
    if (projectSwitcherOpen) homeStatus.textContent = message;
    else setNotice(message);
  };
  try {
    await requestRememberedAccess(source);
    if (epoch !== extensionEpoch) return;
    reopened = await reopenSource(source, "extension", extensionOperation(epoch).signal);
    if (epoch !== extensionEpoch) return;
    await setExtension(reopened.provider, reopened.mount, epoch);
  } catch (error) {
    report(error);
  } finally {
    try { await discardReopenedSource(reopened); }
    catch (error) { report(error); }
    finishExtensionSelection(epoch);
  }
}

function launcherRoot(): URL {
  const root = new URL(".", globalThis.location.href);
  if (root.protocol !== "http:" && root.protocol !== "https:") {
    throw new Error("Launcher requires HTTP or HTTPS");
  }
  return root;
}

function configureLauncherMode(): void {
  for (const element of projectSelect?.querySelectorAll<HTMLElement>(
    ".project-select-card .picker-heading, #select-mode-url, #select-zip, #select-panel-url, .project-choice, .picker-history, .project-launch",
  ) ?? []) {
    element.hidden = true;
  }
  if (folderPanel) folderPanel.hidden = true;
  if (projectSelect) projectSelect.hidden = true;
}

function keepLauncherSession(): void {
  void reconnectLauncherSession();
}

async function reconnectLauncherSession(): Promise<void> {
  while (globalThis.__BRERA_LAUNCHER__ === true) {
    const response = await fetch(new URL("_session", globalThis.location.href)).catch(
      () => null,
    );
    if (response) await response.arrayBuffer().catch(() => undefined);
    await new Promise<void>((resolve) => window.setTimeout(resolve, 250));
  }
}

async function startLauncher(): Promise<void> {
  const epoch = beginProjectSelection();
  if (select) select.hidden = true;
  if (projectSelect) projectSelect.hidden = true;
  try {
    await settingsReady;
    if (epoch !== launchEpoch) return;
    setStatus("Loading game");
    await openProvider(await createUrlProvider(launcherRoot(), globalThis.__BRERA_NATIVE_ROOT_ID__, projectOperation(epoch).signal), epoch);
  } catch (error) {
    if (epoch !== launchEpoch) return;
    console.error(error);
    setStatus(error instanceof Error && error.message === "Launcher requires HTTP or HTTPS"
      ? error.message
      : "Unable to load game");
    if (select) {
      select.hidden = false;
      select.textContent = "Retry";
    }
    if (folderPanel) folderPanel.hidden = false;
    if (projectSelect) projectSelect.hidden = false;
  } finally {
    await finishProjectSelection(epoch);
  }
}

function resetActiveRuntime(owner: RuntimeController, epoch: number): void {
  const game = activeGame;
  if (!game || game.runtime !== owner || game.runtimeEpoch !== epoch) return;
  if (projectSwitcherPause?.runtime === owner) releaseProjectSwitcherPause();
  invalidateRollingPreparation();
  if (runtimeExit?.owner === owner) runtimeExit = null;
  const ownsLoading = loadingEpoch === epoch || !app?.classList.contains("loading");
  activeGame = null;
  activeSummary = null;
  extensionSources = extensionSources.filter(source => !source.automatic);
  extensionManifests = extensionManifests.filter(manifest => !manifest.automatic);
  extensionPendingReselect = false;
  clearInputPresentation();
  clearReplayIdentity();
  stopHotReloadWatch();
  editor.detach();
  updateExtensionLabel();
  if (!ownsLoading) return;
  if (inputForm) inputForm.hidden = true;
  if (playfield) playfield.hidden = true;
  if (projectSelect) projectSelect.hidden = false;
  app?.classList.remove("running");
  app?.classList.add("idle");
  setProjectLoading(false, epoch);
}

function consumeRestartContext(): { project: BreraRestartContext["project"]; extensions: readonly BreraRestartSource[]; automaticPackages?: BreraRestartContext["automaticPackages"] } | null | false {
  const value = globalThis.__BRERA_RESTART_CONTEXT__;
  globalThis.__BRERA_RESTART_CONTEXT__ = undefined;
  if (!globalThis.__BRERA_DESKTOP_NONCE__ || !value || typeof value !== "object") return null;
  const raw = value as Partial<BreraRestartContext>;
  const project = raw.project?.kind === "player" && globalThis.__BRERA_LAUNCHER__ === true
    ? { kind: "player" as const } : normalizeUnknownSource(raw.project);
  const entries = raw.extension === null ? raw.extensions ?? [] : raw.extensions ? null : [raw.extension];
  const selected = Array.isArray(entries) ? normalizeSources(entries) : null;
  if (raw.restarted !== true || !project || project.kind === "local" || project.kind === "library" ||
      !selected?.every((source): source is BreraRestartSource => source !== null && source.kind !== "local") ||
      (raw.automaticPackages !== undefined && (!Array.isArray(raw.automaticPackages) || !raw.automaticPackages.every(pkg => pkg && typeof pkg.path === "string" && pkg.path.length > 0 && typeof pkg.id === "string" && pkg.id.length > 0 && typeof pkg.name === "string" && pkg.name.length > 0 && Number.isInteger(pkg.priority))))) {
    setStatus("Invalid restart context; select the project again");
    return false;
  }
  try {
    const key = `brera.restart.${globalThis.__BRERA_DESKTOP_NONCE__}`;
    if (sessionStorage.getItem(key) === "consumed") return false;
    sessionStorage.setItem(key, "consumed");
  } catch {
    setStatus("Cannot consume restart context; select the project again");
    return false;
  }
  return { project, extensions: selected, automaticPackages: raw.automaticPackages };
}

async function resumeRestart(context: Exclude<ReturnType<typeof consumeRestartContext>, null | false>): Promise<void> {
  await settingsReady;
  if (launchEpoch !== 0) return;
  if (context.project.kind !== "player") {
    await reopenLaunch({ project: context.project, extensions: context.extensions }, true, context.automaticPackages);
    return;
  }
  const epoch = beginProjectSelection();
  const reopened: ReopenedSource[] = [];
  try {
    const operation = projectOperation(epoch);
    const sources = await reopenExtensionSources(context.extensions, reopened, operation);
    const provider = await createUrlProvider(launcherRoot(), globalThis.__BRERA_NATIVE_ROOT_ID__, operation.signal);
    await openProvider(provider, epoch, { selectedOverride: sources, automaticPackages: context.automaticPackages });
  } catch (error) {
    if (epoch === launchEpoch) {
      reportProjectSelectionError(error);
      showLauncherRetry();
    }
  } finally {
    try { await Promise.all(reopened.map(discardReopenedSource)); }
    catch (error) { if (epoch === launchEpoch) reportProjectSelectionError(error); }
    finally { await finishProjectSelection(epoch); }
  }
}

function showLauncherRetry(): void {
  if (globalThis.__BRERA_LAUNCHER__ !== true) return;
  if (select) { select.hidden = false; select.textContent = "Retry"; }
  if (folderPanel) folderPanel.hidden = false;
  if (projectSelect) projectSelect.hidden = false;
}

function nativeRestartContext(source: NonNullable<ActiveProjectSource>): BreraRestartContext {
  const project = globalThis.__BRERA_LAUNCHER__ === true
    ? { kind: "player" as const } : rememberedSources.get(source.provider);
  const selected = launchSources(activeGame?.watch?.selectedExtension() ?? null);
  const { automaticPackages } = source;
  if (!project || project.kind === "local" || project.kind === "library" ||
      !selected?.every((entry): entry is BreraRestartSource => entry.kind !== "local")) {
    throw new Error("This project cannot be reopened after an app restart");
  }
  return selected.length > 1
    ? { project, extension: null, extensions: selected, automaticPackages, restarted: true }
    : { project, extension: selected[0] ?? null, automaticPackages, restarted: true };
}

async function closeActiveGame(owner: RuntimeController, epoch: number): Promise<boolean> {
  const game = activeGame;
  if (!game || game.runtime !== owner || game.runtimeEpoch !== epoch) return false;
  return game.close();
}

async function performRuntimeExit(request: RuntimeExit): Promise<void> {
  if (runtimeExit !== request || request.started || !request.confirmed || projectSelection !== null ||
      !isCurrentRuntime(request.owner, request.epoch)) return;
  request.started = true;
  updateInputAvailability();
  const source = activeGame?.source ?? null;
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  let operationEpoch = launchEpoch;
  try {
    if (nonce && !(request.restart && source?.provider.kind === "zip")) {
      if (request.restart) {
        if (!source || !globalThis.breraDesktopRestart) throw new Error("App restart is unavailable");
        const context = nativeRestartContext(source);
        await desktopPage.ensure();
        await drainRuntimeHostMutations(request.owner);
        await settingsController.flush();
        if (runtimeExit !== request || !isCurrentRuntime(request.owner, request.epoch)) return;
        await globalThis.breraDesktopRestart(JSON.stringify(context), nonce, desktopPage.id);
        await request.owner.dispose().catch(console.error);
      } else {
        if (!globalThis.breraDesktopQuit) throw new Error("App exit is unavailable");
        await desktopPage.ensure();
        await flushSettingsWrites();
        if (runtimeExit !== request || !isCurrentRuntime(request.owner, request.epoch)) return;
        await request.owner.dispose();
        await flushSettingsWrites();
        if (runtimeExit !== request || !isCurrentRuntime(request.owner, request.epoch)) return;
        await globalThis.breraDesktopQuit(nonce, desktopPage.id);
      }
      return;
    }
    if (request.restart && !source) throw new Error("Project restart is unavailable");
    const restartOverlay = request.restart ? activeGame?.memoryOverlay : null;
    if (!await closeActiveGame(request.owner, request.epoch)) return;
    if (restartOverlay) {
      for (const [identity, overlay] of memoryWriteOverlays) {
        if (overlay !== restartOverlay) continue;
        replaceMemoryWriteOverlay(overlay, new Map(), new Set());
        memoryWriteOverlays.delete(identity);
      }
    }
    if (request.restart && source) {
      restartedWithoutInput = true;
      const epoch = beginProjectSelection();
      operationEpoch = epoch;
      try {
        await openProvider(source.provider, epoch, { projectName: source.name, selectedOverride: source.extensions, automaticPackages: source.automaticPackages });
      } finally { await finishProjectSelection(epoch); }
    } else {
      showLauncherRetry();
      setStatus("Game closed. Browser tabs must be closed manually.");
    }
  } catch (error) {
    if (launchEpoch !== operationEpoch) return;
    if (nonce && request.restart && runtimeExit === request && isCurrentRuntime(request.owner, request.epoch)) {
      request.confirmed = false;
      request.started = false;
      updateInputAvailability();
      setStatus(error instanceof Error ? error.message : String(error));
      return;
    }
    if (isCurrentRuntime(request.owner, request.epoch)) {
      resetActiveRuntime(request.owner, request.epoch);
      await request.owner.dispose().catch(() => undefined);
    }
    showLauncherRetry();
    setStatus(error instanceof Error ? error.message : String(error));
  }
}

function desktopStorageIdentity(identity: string, mount: BreraDesktopDirectory | undefined): {
  aliases: readonly string[];
  ambiguous: readonly string[];
  canonical: string | undefined;
} {
  if (identity.startsWith("scoped:")) {
    const separator = identity.lastIndexOf("\0");
    if (separator > "scoped:".length) {
      const scoped = desktopStorageIdentity(identity.slice("scoped:".length, separator), mount);
      const suffix = identity.slice(separator);
      const wrap = (value: string): string => `scoped:${value}${suffix}`;
      return {
        aliases: scoped.aliases.map(wrap),
        ambiguous: scoped.ambiguous.map(wrap),
        canonical: scoped.canonical ? wrap(scoped.canonical) : undefined,
      };
    }
  }
  if (mount && identity === mount.identity) {
    return { aliases: mount.aliases ?? [], ambiguous: mount.ambiguousAliases ?? [], canonical: mount.canonicalIdentity };
  }
  if (globalThis.__BRERA_LAUNCHER__ === true && identity === globalThis.__BRERA_NATIVE_ROOT_ID__) {
    return {
      aliases: globalThis.__BRERA_NATIVE_ROOT_ALIASES__ ?? [],
      ambiguous: globalThis.__BRERA_NATIVE_ROOT_AMBIGUOUS_ALIASES__ ?? [],
      canonical: globalThis.__BRERA_NATIVE_ROOT_CANONICAL__ || undefined,
    };
  }
  return { aliases: [], ambiguous: [], canonical: undefined };
}

async function launch(
  provider: FileProvider,
  bundle: ProgramBundle,
  workspace: EditorSourceWorkspace,
  watch: ReloadWatch,
  epoch: number,
  expectedReplacementRevision: number,
  loadedExtension: LoadedExtensionSelection | null,
  onReady: (() => Promise<void>) | undefined = undefined,
  reloadBaseline: ReloadRevision | null = null,
  baseProject: ProgramBundle = bundle,
  projectName = projectFolderName(provider),
  quickProvider = provider,
  freshOverlay = false,
  timing?: LaunchTiming,
): Promise<ActiveGameRecord | null> {
  if (epoch !== launchEpoch) return null;
  bundle.debugMode ??= debugMode?.checked ?? false;
  const operation = projectOperation(epoch);
  const storageScope = await extensionQuickScope(loadedExtension);
  const quickScope = await quickContinuationScope(bundle, loadedExtension);
  const quickIdentity = quickProvider.identity;
  const nativeIdentity = desktopStorageIdentity(quickIdentity, desktopProviderMounts.get(quickProvider));
  if (epoch !== launchEpoch) return null;
  const nextQuickStore = createProjectQuickStorage(quickProvider, quickIdentity, storageScope, nativeIdentity);
  let memoryWriteOverlay = freshOverlay ? undefined : memoryWriteOverlays.get(provider.identity);
  if (!memoryWriteOverlay) {
    memoryWriteOverlay = createMemoryWriteOverlay(memoryWriteBudget);
    if (!freshOverlay) memoryWriteOverlays.set(provider.identity, memoryWriteOverlay);
  }
  const previousGame = activeGame;
  const previousRuntime = previousGame?.runtime ?? null;
  let prepared: PreparedLaunchRuntime | undefined;
  let adopted = false;
  try {
    if (previousRuntime) {
      setStatus("Validating project");
      prepared = createPreparedLaunchRuntime({
        onCompileProgress: (progress) => {
          if (epoch === launchEpoch) showCompileProgress(progress);
        },
      });
      await operation.wait(prepared.runtime.load(bundle, timing));
      if (epoch !== launchEpoch || activeGame !== previousGame) return null;
      if (!operation.canReplace()) {
        await operation.wait(operation.ready);
        if (epoch !== launchEpoch || activeGame !== previousGame) return null;
      }
      if (operation.replacementRevision !== expectedReplacementRevision) return null;
    }
    try {
      disposingRuntime = previousRuntime;
      await previousRuntime?.dispose();
    } catch (error) {
      if (previousGame) resetActiveRuntime(previousGame.runtime, previousGame.runtimeEpoch);
      throw error;
    } finally {
      if (disposingRuntime === previousRuntime) disposingRuntime = null;
    }
    if (epoch !== launchEpoch || activeGame !== previousGame) {
      if (previousGame) resetActiveRuntime(previousGame.runtime, previousGame.runtimeEpoch);
      return null;
    }
    stopHotReloadWatch();
    activeGame = null;
    clearInputPresentation();
    clearReplayIdentity();
    hotkeysEnabled = false;
    hotkeyQueue = Promise.resolve();
    restorePrompt();
    editor.detach();
    setStatus("Loading project assets");
    if (epoch !== launchEpoch) return null;
    const diagnostics: CompileDiagnostic[] = [];
    let sessionOwner: RuntimeController | null = null;
    let backgroundError: { revision: number; message: string; previousText: string; previousNotice?: string } | null = null;
    const isSelectionBlocked = (owner: RuntimeController): boolean =>
      projectSelection?.epoch === launchEpoch && projectSelection?.owner === owner;
    const isCurrentVisible = (): boolean =>
      sessionOwner !== null &&
      isCurrentRuntime(sessionOwner, epoch) &&
      !isSelectionBlocked(sessionOwner);
    const adapter = createRuntimeHostAdapter({
      provider,
      signal: operation.signal,
      memoryOnly: () => memoryOnly?.checked ?? false,
      overlay: memoryWriteOverlay,
      consoleElement,
      playfield,
      backgroundCanvas,
      clientBackgroundBack,
      clientBackgroundFront,
      renderer,
      islandRenderer,
      inputState,
      get model() { return model; },
      current: isCurrentVisible,
      callbacks: {
        presentationError: (error) => {
          if (!isCurrentVisible() || !status || status.dataset.fault) return;
          const previousText = backgroundError?.revision === statusRevision ? backgroundError.previousText : status.textContent ?? "";
          const previousNotice = backgroundError?.revision === statusRevision && status.dataset.notice === backgroundError.message
            ? backgroundError.previousNotice
            : status.dataset.notice;
          const message = `Client background rendering failed: ${error instanceof Error ? error.message : String(error)}`;
          setStatus(message);
          setNotice(message, true);
          backgroundError = { revision: statusRevision, message, previousText, ...(previousNotice !== undefined ? { previousNotice } : {}) };
        },
        presentationRecovered: () => {
          const failure = backgroundError;
          backgroundError = null;
          if (!failure || !isCurrentVisible() || !status || failure.revision !== statusRevision) return;
          const notice = status.dataset.notice === failure.message ? failure.previousNotice : status.dataset.notice;
          setStatus(failure.previousText);
          if (notice !== undefined) setNotice(notice, true);
        },
        memoryUsage: async (signal) => {
          const read = globalThis.breraDesktopGetMemoryUsage;
          const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
          if (!read || !nonce) throw new Error("GETMEMORYUSAGE requires a supported native host");
          await abortable(desktopPage.ensure(), signal);
          if (!isCurrentVisible()) throw new Error("Runtime is no longer active");
          const value = await abortable(read(nonce, desktopPage.id), signal);
          if (!isCurrentVisible()) throw new Error("Runtime is no longer active");
          if (!/^(0|[1-9][0-9]{0,18})$/.test(value)) throw new Error("Invalid native memory measurement");
          return BigInt(value);
        },
        outputLog: async (host, owner, path, hideInfo, title, version, signal) => {
          const outputModelGeneration = modelGeneration;
          const current = () =>
            isCurrentRuntime(owner, epoch) &&
            !isSelectionBlocked(owner) &&
            modelGeneration === outputModelGeneration;
          const normalized = path || "emuera.log";
          const failure = () => {
            if (!current() || signal?.aborted) return;
            model.systemLine(`*** Failed to write log file ${normalized} ***`);
            renderConsole();
          };
          let written: boolean;
          try {
            written = await queueOutputLogWrite(owner, provider, normalized, signal, async (assertOwned) => {
              if (signal?.aborted) return false;
              const expected = await host.readFileForWrite(normalized, signal);
              const patchVersions = await abortable(outputLogPatchVersions(host, signal), signal);
              if (signal?.aborted || !current()) return false;
              const data = outputLogBytes(model.committedDisplayLogText(), hideInfo, { title, version, patchVersions });
              for (let attempt = 0; attempt < 2; attempt += 1) {
                await assertOwned();
                const baseline = attempt === 0 ? expected : await host.readFileForWrite(normalized, signal);
                await assertOwned();
                if (await host.writeFileIfCurrent(normalized, data, baseline, signal)) {
                  return !signal?.aborted;
                }
              }
              await assertOwned();
              return false;
            });
          } catch (error) {
            failure();
            throw error;
          }
          if (!written) {
            failure();
            return;
          }
          if (!current()) return;
          model.systemLine(`*** Log file written to ${normalized} ***`);
          renderConsole();
        },
        textBox: (command, text) => {
          if (!input) return command === "get" ? "" : 1;
          if (command === "get") return input.value;
          textBoxRevision += 1;
          input.value = command === "set" ? (text ?? "") : "";
          return 1;
        },
        textBoxPosition: (x, y, width) => {
          if (x === null || y === null || width === null) {
            pendingTextBoxPosition = null;
            activeTextBoxPosition = null;
            applyTextBoxPosition(null);
          } else {
            pendingTextBoxPosition = [x, y, width];
          }
          return 1;
        },
      },
    });
    let launchReport: RuntimeLoadReport | null = null;
    let launchReportRevision: number | null = null;
    let launchBoundary: VmEvent["type"] | null = null;
    const launchSession = createLaunchSession({
      epoch,
      isLaunchCurrent: (candidate) => candidate === launchEpoch,
      isRuntimeCurrent: isCurrentRuntime,
      isSelectionBlocked,
      adapter,
      onEvent: (event, owner, eventEpoch) => {
        onEvent(event, owner, eventEpoch);
        if (timing && (event.type === "needInput" || event.type === "halt" || event.type === "fault")) {
          const collected = timing;
          timing = undefined;
          collected.mark(event.type === "needInput" ? "First input" : event.type);
          showLaunchTiming(collected);
          requestAnimationFrame(async () => {
            await document.fonts.ready;
            requestAnimationFrame(() => {
              if (!isCurrentVisible() || epoch !== launchEpoch) return;
              collected.mark("Rendered");
              showLaunchTiming(collected);
            });
          });
        }
        if (operation.committed) return;
        launchBoundary = event.type;
        if (
          launchReportRevision === null && launchReport && isCurrentVisible() &&
          (event.type === "outputBatch" || event.type === "yield")
        ) {
          setLoadReport(launchReport);
          launchReportRevision = statusRevision;
        }
      },
      onDiagnostic: (diagnostic) => diagnostics.push(diagnostic),
      onLoadReport: (report) => {
        launchReport = report;
        timing?.mark(`${report.cacheHit ? "Cache hit" : "Compiled"} · ${report.stats.sourceCount} sources · ${report.stats.sourceBytes} B`);
      },
      beforeExecution: (lineString) => {
        if (replaySession.playing) return;
        recordReplayTimeout(activeInput);
        replayRecorder.hostLine(lineString);
        rollingReplayRecorder.hostLine(lineString);
      },
      onCompileProgress: (progress) => {
        if (!isCurrentVisible()) return;
        if (reloadBusy && reloadProgressStatusRevision !== statusRevision) return;
        if (sourceReloadBusy && (sourceProgressStatusRevision ?? sourceProgressBaselineRevision) !== statusRevision) return;
        showCompileProgress(progress);
        if (reloadBusy) reloadProgressStatusRevision = statusRevision;
        if (sourceReloadBusy) sourceProgressStatusRevision = statusRevision;
      },
      cacheGraphicsHost: () => !replaySession.playing,
      beforeOutput: (event) => {
        if (!replayRecorder.recording && !rollingReplayRecorder.recording && !replaySession.playing) return;
        if (activeInput && isCurrentRuntime(session, epoch) && runtimeState(session) !== "waitingInput") {
          recordReplayTimeout(activeInput);
        }
        const playback = replaySession.playback;
        return Promise.all([
          replayRecorder.event(event),
          rollingReplayRecorder.event(event),
          ...(playback?.trace ? [playback.trace.output(event.ops, playback.signal)] : []),
        ]).then(() => undefined);
      },
      resolveHost: (request) => {
        const response = replaySession.playback?.resolveHost(request);
        if (request.kind === "textBox" && request.command === "get" && response?.type === "text" && input) {
          input.value = response.value;
          textBoxRevision += 1;
        }
        return response;
      },
      hostExchange: (request, response) => {
        if (!replayRecorder.recording && !rollingReplayRecorder.recording && !replaySession.playing) return;
        const playback = replaySession.playback;
        recordReplayTimeout(activeInput);
        return Promise.all([
          replayRecorder.host(request, response),
          rollingReplayRecorder.host(request, response),
          ...(playback?.trace ? [playback.trace.host(request, response, playback.signal)] : []),
        ]).then(() => {
          if (playback?.trace) playback.hostCompleted();
        });
      },
    }, prepared);
    adopted = prepared !== undefined;
    const session = launchSession.runtime;
    sessionOwner = session;
    const fontsReady = launchSession.fontsReady;
    const game = createActiveGame<ActiveProjectSource, ReloadWatch>({
      runtime: session,
      runtimeEpoch: epoch,
      launchEpoch: epoch,
      provider,
      adapter,
      session: launchSession,
      memoryOverlay: memoryWriteOverlay,
      projectName,
      project: baseProject,
      isLaunchCurrent: (candidate) => candidate === launchEpoch,
      isRuntimeCurrent: (owner, candidateEpoch) =>
        activeGame?.runtime === owner && activeGame.runtimeEpoch === candidateEpoch,
      isSelectionBlocked,
      publish: (candidate) => {
        if (activeGame && activeGame !== candidate) {
          throw new Error("another runtime is already active");
        }
        activeGame = candidate;
      },
      unpublish: (candidate) => {
        resetActiveRuntime(candidate.runtime, candidate.runtimeEpoch);
      },
    });
    const transaction = createLaunchTransaction({
      signal: operation.signal,
      isCurrent: launchSession.launchCurrent,
      dispose: () => game.abort(),
    });
    try {
      game.publish();
      prepared?.publishMetadata();
      bindProjectLoading(session, epoch);
      setStatus("Preparing project");
      const preview = timing?.start("Preview");
      const { loadLabel, consoleDisplay } = await transaction.wait(session.prepareProject(bundle));
      preview?.();
      const fontWait = timing?.start("Console fonts");
      showLoadingConsole(loadLabel, consoleDisplay, loadedExtension);
      setStatus("Fingerprinting project");
      const identified = timing?.start("Fingerprint");
      const [fingerprint] = await transaction.wait(Promise.all([
        watch.fingerprint(bundle, { signal: operation.signal }, loadedExtension ? undefined : reloadBaseline?.projectResources)
          .then(value => { identified?.(); return value; }),
        prepared ? undefined : session.load(bundle, timing),
        fontsReady.then(async () => {
          operation.signal.throwIfAborted();
          await loadConsoleFont(loadLabel);
          fontWait?.();
        }),
      ]));
      replayFingerprint = fingerprint;
      rollingReplayRecorder.cancel();
      setStatus("Starting project");
      editor.attach(session, bundle, workspace, diagnostics, replayActions(session, watch));
      setReplayIdentity(bundle, fingerprint, epoch);
      viewport?.sync(true);
      if (copyConsole) copyConsole.disabled = false;
      if (resetConsoleSize) resetConsoleSize.hidden = false;
      game.setWatch(watch);
      await transaction.wait(initializeHotReloadWatch(watch, session, epoch, reloadBaseline));
      game.setReady(watch, nextQuickStore, loadedExtension !== null, quickScope);
      quickUi.updateButtons();
      setStatus("Running");
      await transaction.wait(Promise.resolve(onReady?.()));
      timing?.mark("Starting VM");
      await transaction.wait(session.start());
      transaction.commit();
      if (freshOverlay) memoryWriteOverlays.set(provider.identity, memoryWriteOverlay);
      operation.commit();
      updateRuntimePresentation();
      if (
        game.visible() && launchBoundary !== "quit" &&
        (launchReportRevision === null ||
          (statusRevision === launchReportRevision + 1 &&
            (launchBoundary === "needInput" || launchBoundary === "halt" ||
              launchBoundary === "fault" || launchBoundary === "debugPause")))
      ) setLoadReport(launchReport);
      return game;
    } catch (error) {
      try {
        await transaction.abort();
      } catch (cleanupError) {
        throw new AggregateError([error, cleanupError], "Project launch failed and cleanup could not finish");
      }
      throw error;
    }
  } finally {
    if (prepared && !adopted) await prepared.dispose();
  }
}

function showLoadingConsole(loadLabel: string | null, consoleDisplay: ConsoleDisplay, loadedExtension: LoadedExtensionSelection | null): void {
  resetConsoleModel();
  debug.reset();
  if (projectSelect) projectSelect.hidden = true;
  if (playfield) playfield.hidden = false;
  if (inputForm) inputForm.hidden = false;
  app?.classList.remove("idle");
  app?.classList.add("running");
  for (const button of [hotReloadToggle, copyConsole, quickSave, quickLoad, editorButton]) {
    if (!button) continue;
    button.hidden = false;
    button.disabled = true;
  }
  updateRuntimePresentation();
  updateHotReloadWatch();
  applyInputBarState();
  renderExtensionPanel(loadedExtension, [], true, false);
  setExtensionPanelGame(true, !!loadedExtension || extensionSources.length > 0);
  clearConsoleDimensions();
  applyConsoleDisplay(consoleDisplay);
  viewport?.sync();
  applyConsoleSizeVisibility();
  previewedLoadLabel = loadLabel;
  if (loadLabel) model.systemLine(loadLabel);
  renderConsole();
}

function showCompileProgress({ phase, completed, total, retainedSourceBytes, instructionCount }: WorkerCompileProgress): void {
  const count = total > 0 ? ` ${completed}/${total}` : "";
  const retained = Number(retainedSourceBytes) / (1024 * 1024);
  const memory = retained > 0 ? ` · ${retained.toFixed(1)} MiB source` : "";
  const instructions = instructionCount > 0 ? ` · ${instructionCount.toLocaleString()} instructions` : "";
  setStatus(`Compiling ${phase}${count}${memory}${instructions}`);
}

async function loadConsoleFont(label: string | null): Promise<void> {
  if (!consoleElement) return;
  const style = getComputedStyle(consoleElement);
  await document.fonts.load(
    [style.fontStyle, style.fontWeight, style.fontSize, style.fontFamily]
      .filter(Boolean)
      .join(" "),
    ` -あ日가${label ?? ""}`,
  );
}

function applyInputBarState(): void {
  inputForm?.classList.toggle("collapsed", inputCollapsed);
  app?.classList.toggle("input-collapsed", inputCollapsed);
  inputToggle?.setAttribute("aria-expanded", String(!inputCollapsed));
  if (inputToggle) {
    inputToggle.title = inputCollapsed ? "Expand input" : "Collapse input";
  }
  if (!inputCollapsed) {
    applyTextBoxPosition(activeTextBoxPosition);
    if (activeInput?.acceptInput && shouldFocusCommandInput()) input?.focus();
  }
}

function shouldFocusCommandInput(): boolean {
  const focused = document.activeElement;
  if (!focused || focused === input || !(focused instanceof HTMLElement)) return true;
  if (focused.closest("#extension-panel")) return false;
  if (
    focused === inputToggle ||
    consoleElement?.contains(focused) ||
    playfield?.contains(focused)
  )
    return true;
  return !focused.matches("input, textarea, select, button, [contenteditable], [contenteditable='true']");
}

async function outputLogPatchVersions(host: ProjectHost, signal?: AbortSignal): Promise<string[]> {
  try {
    const files = await host.listFiles("patch_versions", false, undefined, signal);
    if (!files.found) return [];
    const decoder = new TextDecoder();
    const versions: string[] = [];
    for (const path of files.paths
      .filter((path) => path.toLowerCase().endsWith(".txt"))
      .sort()) {
      const data = await host.readFile(path, signal);
      if (data) versions.push(decoder.decode(data).trim());
    }
    return versions;
  } catch {
    return [];
  }
}

function applyTextBoxPosition(
  position: readonly [number, number, number] | null,
): void {
  if (!input) return;
  if (!position || !consoleElement) {
    input.style.removeProperty("position");
    input.style.removeProperty("left");
    input.style.removeProperty("top");
    input.style.removeProperty("width");
    input.style.removeProperty("z-index");
    return;
  }
  const rect = consoleElement.getBoundingClientRect();
  const height = input.offsetHeight;
  const left = Math.max(0, Math.min(position[0], rect.width - 50));
  const width = Math.max(50, Math.min(position[2], rect.width - left));
  const top = Math.max(
    0,
    Math.min(rect.height - position[1] - height, rect.height - height),
  );
  input.style.position = "fixed";
  input.style.left = `${rect.left + left}px`;
  input.style.top = `${rect.top + top}px`;
  input.style.width = `${width}px`;
  input.style.zIndex = "50";
}

async function selectLocalExtension(): Promise<void> {
  const epoch = beginExtensionSelection();
  let mount: BreraDesktopDirectory | null = null;
  try {
    if (globalThis.__BRERA_DESKTOP__ === true) {
      mount = await pickDesktopDirectory("extension");
      if (!mount) return;
      if (epoch !== extensionEpoch) {
        await discardDesktopMount(mount, false);
        return;
      }
      const provider = await createDesktopDirectoryProvider(mount, extensionOperation(epoch).signal);
      if (!desktopMountCurrent(mount)) {
        await discardDesktopMount(mount, false);
        throw new DOMException("Desktop page session changed", "AbortError");
      }
      rememberDesktopProvider(provider, mount);
      if (epoch !== extensionEpoch) {
        await discardDesktopMount(mount, false);
        return;
      }
      await setExtension(provider, mount, epoch);
      return;
    }
    if (!window.showDirectoryPicker)
      throw new Error("File System Access API is unavailable");
    const root = await window.showDirectoryPicker({
      mode: "readwrite",
      id: "brera-extension",
    });
    if (epoch !== extensionEpoch) return;
    const provider = rememberProvider(new LocalFileProvider(root), { kind: "local", name: root.name, handle: root });
    await setExtension(provider, null, epoch);
  } catch (error) {
    if (mount) {
      try {
        await discardDesktopMount(mount, epoch === extensionEpoch, () => epoch === extensionEpoch);
      } catch {
        return;
      }
    }
    if (epoch === extensionEpoch)
      setPickerStatus(error instanceof Error ? error.message : String(error));
  } finally {
    finishExtensionSelection(epoch);
  }
}

async function gameExtensionRoot(provider: FileProvider, signal?: AbortSignal): Promise<FileProvider | null> {
  const matches = (await abortable(provider.list("", signal), signal)).filter(
    entry => entry.directory && entry.path.toLowerCase() === "extensions",
  );
  if (!matches.length) return null;
  const match = matches.find(entry => entry.path === "extensions") ?? (matches.length === 1 ? matches[0] : null);
  if (!match) throw new Error("Multiple folders match extensions/. Rename the game extension folder to extensions.");
  return new ScopedFileProvider(provider, match.path);
}

function launchPackages(source?: LoadedExtensionSource) {
  return (source?.extensions ?? []).map(({ packagePath: path, manifest: { id, name, priority } }) => ({ path, id, name, priority }));
}

function packageOverrides(packages: NonNullable<LaunchSource["packages"]>): Map<string, ExtensionOverride> {
  return new Map(packages.map(pkg => [pkg.path, { id: pkg.id, enabled: true, priority: pkg.priority }]));
}

function launchSources(selection: LoadedExtensionSelection | null): LaunchSource[] | null {
  const selected: LaunchSource[] = [];
  for (const source of selection?.sources ?? []) {
    if (source.automatic || !source.extensions.length) continue;
    const remembered = installedLibrary(source.root) ? installedSource : rememberedSources.get(source.root);
    if (!remembered) return null;
    selected.push({ ...remembered, packages: launchPackages(source) });
  }
  return selected;
}

async function projectExtensionSources(
  provider: FileProvider, external: readonly ExtensionSource[], signal: AbortSignal, automaticPackages?: LaunchSource["packages"],
): Promise<readonly ExtensionSource[]> {
  const sources: ExtensionSource[] = [];
  const automatic = await gameExtensionRoot(provider, signal);
  if (automaticPackages?.length && !automatic) throw new Error("Game extensions changed. Review the extension selection.");
  if (automatic) {
    sources.push(automaticPackages === undefined
      ? await configuredSource(automatic, signal, "Game · extensions/", true)
      : { root: automatic, label: "Game · extensions/", automatic: true, frozen: true, overrides: packageOverrides(automaticPackages) });
  }
  for (const source of external) {
    if (!installedLibrary(source.root)) {
      sources.push(source);
      continue;
    }
    const root = await extensionLibrary();
    const packages = new Set((await root.list("", signal)).map(entry => entry.path));
    const overrides = new Map(source.overrides);
    for (const [path, value] of overrides) {
      if (value.enabled && !packages.has(path)) throw new Error("Installed extensions changed. Review the installed selection.");
    }
    for (const path of packages) if (!overrides.has(path)) overrides.set(path, { enabled: false });
    sources.push({ ...source, root, overrides });
  }
  return sources;
}

function manifestsOf(selection: LoadedExtensionSelection | null): ExtensionManifest[] {
  return selection?.extensions.map(entry => entry.manifest) ?? [];
}

function selectableSources(): readonly ExtensionSource[] {
  return chosenProject ? extensionSources.filter(source => !source.automatic) : extensionSources;
}

async function editExtensionSelection(installed: boolean, focusId?: string): Promise<void> {
  const epoch = beginExtensionSelection();
  try {
    const operation = extensionOperation(epoch);
    let sources = selectableSources();
    const installedSelection = sources.find(source => installedLibrary(source.root));
    if (installed || installedSelection) {
      const library = await operation.wait(extensionLibrary());
      const source = installedSelection ? { ...installedSelection, root: library }
        : await configuredSource(library, operation.signal, installedSource.name);
      sources = [...sources.filter(entry => !installedLibrary(entry.root)), source];
    }
    const root = chosenProject ? await operation.wait(gameExtensionRoot(chosenProject.provider, operation.signal)) : null;
    const context = root ? [await configuredSource(root, operation.signal, "Game · extensions/", true)] : [];
    const changed = await manageExtensions(sources, operation.signal, validateSelectedTargets, "", focusId, context);
    if (!changed) return;
    await applyExtensionSelection(changed.sources, epoch, changed.manifests);
    if (epoch === extensionEpoch && changed.sources.some(source => installedLibrary(source.root))) {
      void recentSelections.history.rememberExtension(installedSource);
    }
  } catch (error) {
    if (epoch === extensionEpoch) setPickerStatus(error instanceof Error ? error.message : String(error));
  } finally {
    finishExtensionSelection(epoch);
  }
}

function validateSelectedTargets(manifests: readonly ExtensionManifest[]): void {
  if (activeGame && !chosenProject && projectSelection?.epoch !== launchEpoch) {
    assertExtensionTargets(manifests, activeGame.project, activeGame.projectName);
  }
}

function sourceLabel(source?: RememberedSource, mount?: BreraDesktopDirectory | null): string | undefined {
  if (source?.kind === "url") {
    const url = new URL(source.url);
    return url.origin + url.pathname;
  }
  if (source?.kind === "library") return source.name;
  const name = mount?.name ?? source?.name;
  return name ? "Folder · " + name : undefined;
}

async function setExtension(
  provider: FileProvider,
  mount: BreraDesktopDirectory | null,
  epoch: number,
): Promise<void> {
  const operation = extensionOperation(epoch);
  setPickerStatus("Loading extension");
  const remembered = rememberedSources.get(provider);
  const source = await configuredSource(provider, operation.signal, sourceLabel(remembered, mount));
  const sources = [...selectableSources()];
  let replace = -1;
  for (const [index, entry] of sources.entries()) {
    if (entry.automatic) continue;
    const other = rememberedSources.get(entry.root);
    if (entry.root.identity === provider.identity || (remembered && other && await sourcesEqual(remembered, other))) {
      replace = index;
      break;
    }
  }
  if (replace === -1) sources.push(source);
  else sources[replace] = source;
  await applyExtensionSelection(sources, epoch);
  if (remembered && epoch === extensionEpoch) void recentSelections.history.rememberExtension(remembered);
}

async function applyExtensionSelection(
  sources: readonly ExtensionSource[], epoch: number, validated?: readonly ExtensionManifest[],
): Promise<void> {
  const operation = extensionOperation(epoch);
  const manifests = validated ?? await operation.wait(discoverEnabledManifests(sources, { signal: operation.signal }));
  operation.signal.throwIfAborted();
  const mounts = extensionMounts(sources);
  if (!mounts.every(desktopMountCurrent)) throw new Error("Desktop session expired. Select the extensions again.");
  const previous = extensionMounts(extensionSources);
  if (chosenProject && activeGame) {
    extensionSources = [...extensionSources.filter(source => source.automatic), ...sources];
    extensionManifests = [...extensionManifests.filter(manifest => manifest.automatic), ...manifests]
      .sort((a, b) => a.priority - b.priority || compareUtf8(a.id, b.id));
  } else {
    extensionSources = sources;
    extensionManifests = manifests;
  }
  extensionPendingReselect = activeGame !== null && projectSelection?.epoch !== launchEpoch;
  updateExtensionLabel();
  setPickerStatus(
    extensionPendingReselect && !projectSwitcherOpen
      ? "Extensions changed. Restart to apply."
      : `Extension ready: ${extensionReadyLabel(manifests)}`,
  );
  finishExtensionSelection(epoch);
  await Promise.all(previous.map(mount => releaseUnusedDesktopExtensionMount(mount, () => epoch === extensionEpoch)));
  if (epoch === extensionEpoch) showDirectoryWarnings(...mounts);
}

async function setUrlExtension(url: string): Promise<void> {
  const epoch = beginExtensionSelection();
  try {
    setPickerStatus("Detecting extension source");
    const provider = await createUrlProvider(url, undefined, extensionOperation(epoch).signal);
    rememberUrlProvider(provider, url);
    if (epoch !== extensionEpoch) return;
    await setExtension(provider, null, epoch);
    if (epoch === extensionEpoch) showExtensionUrl(false);
  } catch (error) {
    if (epoch === extensionEpoch)
      setPickerStatus(error instanceof Error ? error.message : String(error));
  } finally {
    finishExtensionSelection(epoch);
  }
}

async function clearLoadedExtension(): Promise<void> {
  const epoch = beginExtensionSelection();
  try {
    await applyExtensionSelection(selectableSources().filter(source => source.automatic), epoch);
    if (epoch === extensionEpoch) setPickerStatus(extensionPendingReselect && !projectSwitcherOpen
      ? "External extensions cleared. Restart to apply." : "External extensions cleared");
  } catch (error) {
    if (epoch === extensionEpoch) setPickerStatus(error instanceof Error ? error.message : String(error));
  } finally {
    finishExtensionSelection(epoch);
  }
}

function updateExtensionLabel(): void {
  const playing = !!activeGame && !projectSwitcherOpen;
  const selected = chosenProject ? extensionManifests.filter(manifest => !manifest.automatic) : extensionManifests;
  if (chosenProject) {
    launchSummary.lastElementChild!.textContent = selected.map(manifest => manifest.name).join(", ") || "No external extensions";
  }
  renderExtensionPanel(activeGame?.watch?.selectedExtension() ?? null, selected, playing, playing && extensionPendingReselect);
  setExtensionPanelGame(playing, extensionSources.length > 0);
  if (extensionLabel) {
    const label = extensionReadyLabel(selected);
    extensionLabel.textContent = extensionPendingReselect ? `${label} (pending)` : label;
    const details = selected.map(manifest => `${manifest.name} (priority ${manifest.priority})`).join(" → ");
    extensionLabel.title = details + (extensionPendingReselect ? " · Pending restart" : "");
    extensionLabel.setAttribute("aria-label", extensionLabel.title || "No extension selected");
  }
  if (clearExtension) clearExtension.hidden = !extensionSources.some(source => !source.automatic);
  if (manageSelected) manageSelected.hidden = !selectableSources().length;
}

function rememberSummary(summary: ExtensionSummary | null): void {
  lastSummary = summary;
  if (lastReportButton) lastReportButton.hidden = !summary;
}

function summarizeExtensions(
  selection: LoadedExtensionSelection, report: ExtensionReport, revision: ReloadRevision,
): ExtensionSummary {
  return extensionSummary(selection, report, resourceConflicts(selection, revision.projectResources, revision.extensionResources));
}

function assertExtensionTargets(manifests: readonly ExtensionManifest[], project: ProgramBundle, folderName: string): void {
  for (const manifest of manifests) assertExtensionTarget(manifest, project, folderName);
}

function extensionReadyLabel(manifests: readonly ExtensionManifest[]): string {
  if (!manifests.length) return "None";
  return manifests.length === 1 ? manifests[0]!.name : `${manifests.length} extensions`;
}

function projectFolderName(provider: FileProvider): string {
  if (provider.kind === "zip") return rememberedSources.get(provider)?.name ?? "ZIP game";
  if (provider.identity.startsWith("local:")) {
    const identity = provider.identity.slice("local:".length);
    const separator = identity.lastIndexOf(":");
    return separator < 0 ? identity : identity.slice(0, separator);
  }
  try {
    const path = new URL(provider.identity).pathname.replace(/\/+$/, "");
    return decodeURIComponent(path.slice(path.lastIndexOf("/") + 1));
  } catch {
    return "";
  }
}

function invalidateActiveReplay(): boolean {
  invalidateRollingPreparation();
  const recorded = replayRecorder.recording || rollingReplayRecorder.recording;
  replayRecorder.cancel();
  rollingReplayRecorder.cancel();
  return recorded;
}

function replayActions(
  activeRuntime: RuntimeController,
  watch: ReloadWatch,
): EditorReplayActions {
  const actionEpoch = currentRuntimeEpoch();
  let sourceReloadStatus: string | null = null;
  return {
    async start() {
      if (replaySession.busy) throw new Error("a replay is already running");
      if (replayDebuggerChanges) throw new Error("wait for debugger changes before recording");
      if (quickUi.busy()) throw new Error("quick save or load is running");
      if (replayRecorder.recording) throw new Error("stop the active recording first");
      if (reloadInProgress()) throw new Error("hot reload is running");
      if (sourceReloadBusy) throw new Error("source reload is running");
      const identity = replayIdentityStore.current;
      if (!replayFingerprint || !identity || identity.epoch !== actionEpoch ||
        identity.fingerprint !== replayFingerprint) {
        throw new Error("replay identity is unavailable; refresh the project before recording");
      }
      if (!activeInput) throw new Error("replay recording requires a stable input state");
      invalidateRollingPreparation();
      const inputEvent = activeInput;
      const fingerprint = replayFingerprint;
      const game = activeGame;
      if (!game || game.runtime !== activeRuntime) throw new Error("project changed before replay recording started");
      const epoch = actionEpoch;
      const { signal } = replaySession.begin(activeRuntime, "preparing");
      try {
        watch.invalidateFingerprint();
        const replayIdentity = await runtimeReplayProjectFingerprint(
          identity.bundle, game.provider, watch.selectedExtension(), game.memoryOverlay,
          { signal }, watch.resourceInventory(identity.fingerprint), identity.fingerprint,
        );
        if (!replaySession.owns(signal) || signal.aborted || !isCurrentRuntime(activeRuntime, epoch)) throw new ReplayCancellationError();
        if (activeInput !== inputEvent || runtimeState(activeRuntime) !== "waitingInput" ||
          inputInteractionBlocked() || replayIdentityStore.current !== identity || activeGame !== game || !replayIdentity.current()) {
          throw new Error("replay recording input changed while arming");
        }
        replaySession.capture(signal);
        const runtimeBytes = await snapshotRuntime(activeRuntime, signal);
        signal.throwIfAborted();
        if (
          !replaySession.owns(signal) ||
          !isCurrentRuntime(activeRuntime, epoch) ||
          activeInput !== inputEvent ||
          !replayIdentity.current() ||
          runtimeState(activeRuntime) !== "waitingInput" ||
          replayFingerprint !== fingerprint ||
          reloadInProgress() ||
          sourceReloadBusy ||
          quickUi.busy()
        ) {
          throw new Error("replay recording input changed while arming");
        }
        reportedReplayFailure = null;
        replayRecorder.start(
          replayIdentity.fingerprint,
          runtimeBytes,
          model.snapshot(),
          false,
          runtimeDebuggerBreakpoints(activeRuntime),
          runtimeReplaySharedMemoryNextHandle(activeRuntime),
          game.memoryOverlay,
          undefined,
          captureReplayPrompt(),
        );
      } finally {
        if (replaySession.finish(signal)) scheduleHotReloadCheck();
      }
    },
    async stopAndExport() {
      const controller = replaySession.begin(activeRuntime, "exporting");
      let pause: RuntimeSelectionPause | null = null;
      let timeout: ReturnType<typeof setTimeout> | undefined;
      try {
        pause = pauseRuntimeForSelection(activeRuntime);
        timeout = setTimeout(() => controller.abort(new Error("replay export could not pause the runtime within 30 seconds")), 30_000);
        await abortable(pause.ready, controller.signal);
        clearTimeout(timeout);
        if (!isCurrentRuntime(activeRuntime, actionEpoch) || !replaySession.owns(controller.signal)) throw new ReplayCancellationError();
        const { data, failure, commit } = await replayRecorder.prepareExport(controller.signal);
        downloadFile(data, `brera-${new Date().toISOString().replaceAll(":", "-")}.brera-replay`);
        commit();
        if (failure) return `Replay exported through the last completed step. Recording stopped: ${failure.message}`;
      } catch (error) {
        if (controller.signal.aborted && replayRecorder.failure) {
          throw new ReplayCancellationError(`Replay export cancelled. Recording stopped: ${replayRecorder.failure.message}. Earlier completed steps can still be exported.`);
        }
        throw error;
      } finally {
        clearTimeout(timeout);
        try {
          await pause?.resume();
        } finally {
          if (replaySession.finish(controller.signal)) scheduleHotReloadCheck();
        }
      }
    },
    cancelStart() {
      replaySession.cancelStart(activeRuntime);
    },
    cancelExport() {
      if (!replaySession.cancelExport(activeRuntime)) return;
      replayRecorder.cancelPendingBoundary();
      if (rollingReplayRecorder.cancelPendingBoundary()) {
        setNotice("Rolling replay stopped at an incomplete input boundary.");
      }
    },
    async importAndReplay(file) {
      if (replaySession.busy) throw new Error("a replay is already running");
      if (quickUi.busy()) throw new Error("quick save or load is running");
      if (replayRecorder.recording) throw new Error("stop the active recording first");
      if (reloadInProgress()) throw new Error("hot reload is running");
      if (sourceReloadBusy) throw new Error("source reload is running");
      invalidateRollingPreparation();
      const { signal } = replaySession.begin(activeRuntime, "importing");
      const epoch = actionEpoch;
      const importedInput = activeInput;
      let replayed = false;
      try {
        const document = await decodeReplayFile(file, signal);
        await coordinateSessionOperation(activeRuntime, async () => {
          signal.throwIfAborted();
          if (!isCurrentRuntime(activeRuntime, epoch))
            throw new Error("project changed before replay import started");
          if (!replaySession.owns(signal)) throw new ReplayCancellationError();
          if (replayRecorder.recording) throw new Error("stop the active recording first");
          if (reloadInProgress()) throw new Error("hot reload is running");
          if (activeInput !== importedInput) throw new Error("Input changed while the replay was loading; retry the import.");
          if (inputInteractionBlocked()) throw new Error("finish the current input operation before replaying");
          const state = runtimeState(activeRuntime);
          if (state !== "waitingInput" && state !== "paused" && state !== "halted") {
            throw new Error("runtime is busy; retry the replay when it is waiting");
          }
          const identity = replayIdentityStore.current;
          if (!identity || identity.epoch !== epoch || identity.fingerprint !== replayFingerprint) {
            throw new Error("project changed before replay import started");
          }
          const game = activeGame;
          if (!game || game.runtime !== activeRuntime) throw new ReplayCancellationError();
          watch.invalidateFingerprint();
          const replayIdentity = await runtimeReplayProjectFingerprint(
            identity.bundle, game.provider, watch.selectedExtension(), game.memoryOverlay,
            { signal }, watch.resourceInventory(identity.fingerprint), identity.fingerprint,
          );
          await runReplay(
            activeRuntime,
            replayIdentity.fingerprint,
            document,
            epoch,
            signal,
            () => isCurrentRuntime(activeRuntime, epoch) &&
              replaySession.owns(signal) && !signal.aborted &&
              activeInput === importedInput &&
              !inputInteractionBlocked(false) &&
              replayIdentityStore.current === identity &&
              activeGame === game && replayIdentity.current() &&
              ["waitingInput", "paused", "halted"].includes(runtimeState(activeRuntime)),
          );
          replayed = true;
        });
      } finally {
        if (replaySession.finish(signal)) {
          if (replayed) {
            rollingReplayRecorder.cancel();
            await ensureRollingReplay(activeRuntime, epoch).catch(() => {
              if (isCurrentRuntime(activeRuntime, epoch)) rollingReplayRecorder.cancel();
            });
          }
          scheduleHotReloadCheck();
        }
      }
    },
    cancelImport() {
      replaySession.cancelImport(activeRuntime);
    },
    async exportRecent() {
      if (!rollingReplayRecorder.recording) throw new Error("rolling replay is empty");
      const document = await rollingReplayRecorder.snapshot();
      const data = await encodeReplay(document, undefined, undefined, { snapshot: false });
      downloadFile(data, `brera-recent-${new Date().toISOString().replaceAll(":", "-")}.brera-replay`);
      return { steps: document.steps.length, bytes: data.byteLength };
    },
    async exportDiagnostics() {
      const data = new TextEncoder().encode(JSON.stringify(await redactedDiagnostics(activeRuntime, replayFingerprint), null, 2));
      downloadFile(data, `brera-diagnostics-${new Date().toISOString().replaceAll(":", "-")}.json`);
    },
    cancel() {
      replayRecorder.cancel();
    },
    invalidate() {
      const recorded = invalidateActiveReplay();
      editor.resetReplayControls(
        recorded ? "Replay recordings reset after variable change." : undefined,
      );
      void ensureRollingReplay(activeRuntime, actionEpoch).catch(() => {
        if (isCurrentRuntime(activeRuntime, actionEpoch)) rollingReplayRecorder.cancel();
      });
      return recorded;
    },
    async sourceWritten(write, signal) {
      persistentSourceRevision += 1;
      replayFingerprint = "";
      clearReplayIdentity();
      const recorded = invalidateActiveReplay();
      editor.resetReplayControls(
        recorded ? "Replay recordings reset after source save." : "Replay disabled until source identity refreshes.",
      );
      const before = reloadRevision;
      if (write && before && watch === activeGame?.watch && isCurrentRuntime(activeRuntime, actionEpoch)) {
        const after = await watch.writtenRevision(before, write, signal).catch(() => null);
        if (after && !signal?.aborted && reloadRevision === before && watch === activeGame?.watch && isCurrentRuntime(activeRuntime, actionEpoch)) {
          reloadRevision = after;
          rejectedReload = null;
        }
      }
    },
    async sourceReloaded(bundle) {
      const epoch = actionEpoch;
      if (!isCurrentRuntime(activeRuntime, epoch)) return;
      const fingerprint = await watch.fingerprint(bundle);
      if (!isCurrentRuntime(activeRuntime, epoch)) return;
      replayFingerprint = fingerprint;
      setReplayIdentity(bundle, fingerprint, epoch);
      invalidateActiveReplay();
      editor.resetReplayControls("Replay recorder reset after source reload.");
      await ensureRollingReplay(activeRuntime, epoch);
    },
    ready() {
      const identity = replayIdentityStore.current;
      return Boolean(identity && replayFingerprint && identity.epoch === actionEpoch && identity.fingerprint === replayFingerprint);
    },
    sourceWriteUncertain(message) {
      if (!isCurrentRuntime(activeRuntime, actionEpoch)) {
        const notice = `Previous project: ${message}`;
        setStatus(notice);
        setNotice(notice, true);
        return;
      }
      setStatus(message);
      setNotice(message, true);
    },
    sourceReloadBusy(busy) {
      if (!isCurrentRuntime(activeRuntime, actionEpoch)) return;
      if (busy && !sourceReloadBusy) {
        sourceReloadStatus = status?.textContent ?? null;
        sourceProgressStatusRevision = null;
        sourceProgressBaselineRevision = statusRevision;
      }
      sourceReloadBusy = busy;
      if (!busy) {
        if (sourceProgressStatusRevision !== null && statusRevision === sourceProgressStatusRevision) {
          const state = runtimeState(activeRuntime);
          setStatus(state === "waitingInput" ? "Waiting input" : state === "halted" ? "Stopped" : sourceReloadStatus ?? "Running");
        }
        sourceReloadStatus = null;
        sourceProgressStatusRevision = null;
      }
      updateInputAvailability();
    },
    busy() {
      return replaySession.busy || quickUi.busy();
    },
    recording() {
      return replayRecorder.recording;
    },
    beginDebuggerChange() {
      replayDebuggerChanges += 1;
      replayDebuggerRevision += 1;
      invalidateRollingPreparation();
      const hadRolling = rollingReplayRecorder.recording;
      rollingReplayRecorder.cancel();
      if (hadRolling) setNotice("Rolling replay reset after debugger change.");
      return () => {
        replayDebuggerChanges -= 1;
        if (replayDebuggerChanges || !isCurrentRuntime(activeRuntime, actionEpoch)) return;
        void ensureRollingReplay(activeRuntime, actionEpoch).catch(() => {
          if (isCurrentRuntime(activeRuntime, actionEpoch)) rollingReplayRecorder.cancel();
        });
      };
    },
  };
}

function invalidateRollingPreparation(): void {
  rollingPreparation?.controller.abort();
  rollingPreparation = null;
}

function prepareRollingFingerprint(
  game: ActiveGameRecord,
  identity: NonNullable<typeof replayIdentityStore.current>,
): ReturnType<typeof runtimeReplayProjectFingerprint> {
  if (rollingPreparation?.game === game && rollingPreparation.identity === identity) return rollingPreparation.promise;
  invalidateRollingPreparation();
  const controller = new AbortController();
  const promise = (async () => {
    if (!game.watch) throw new Error("project resources are unavailable");
    game.watch.invalidateFingerprint();
    return runtimeReplayProjectFingerprint(
      identity.bundle, game.provider, game.watch.selectedExtension(), game.memoryOverlay,
      { signal: controller.signal }, game.watch.resourceInventory(identity.fingerprint), identity.fingerprint,
    );
  })();
  const preparation = { game, identity, controller, promise };
  rollingPreparation = preparation;
  void promise.finally(() => {
    if (rollingPreparation === preparation) rollingPreparation = null;
  }).catch(() => undefined);
  return promise;
}

function rollingResourceRefresh(
  game: ActiveGameRecord,
  watch: ReloadWatch,
  resources: Awaited<ReturnType<typeof runtimeReplayProjectFingerprint>>,
) {
  const host = game.adapter.host;
  let checkedGeneration = host.resourceMutationGeneration;
  let checkedFingerprint = replayFingerprint;
  return (signal: AbortSignal) => {
    const identity = replayIdentityStore.current;
    const generation = host.resourceMutationGeneration;
    if (!identity || activeGame !== game ||
      (generation === checkedGeneration && identity.fingerprint === checkedFingerprint)) return null;
    checkedGeneration = generation;
    checkedFingerprint = identity.fingerprint;
    if (resources.current()) return null;
    const current = () => activeGame === game && replayIdentityStore.current === identity &&
      generation === host.resourceMutationGeneration;
    return (async () => {
      const baseline = watch.resourceInventory(identity.fingerprint);
      const extension = watch.selectedExtension();
      const projection = await projectedReplayProjectFingerprint(identity.bundle, extension, baseline, game.memoryOverlay, signal);
      if (!current() || !projection.current()) {
        checkedGeneration = -1;
        return null;
      }
      if (projection.fingerprint === resources.fingerprint) {
        resources = projection;
        return null;
      }
      watch.invalidateFingerprint();
      const next = await runtimeReplayProjectFingerprint(
        identity.bundle, game.provider, extension, game.memoryOverlay,
        { signal }, baseline, identity.fingerprint,
      );
      if (!current() || !next.current()) {
        checkedGeneration = -1;
        return null;
      }
      resources = next;
      return { fingerprint: next.fingerprint, overlay: game.memoryOverlay };
    })().catch(error => {
      if (error instanceof ReplayResourceMismatchError) return null;
      throw error;
    });
  };
}

async function ensureRollingReplay(
  activeRuntime: RuntimeController,
  epoch = currentRuntimeEpoch(),
): Promise<void> {
  if (!isCurrentRuntime(activeRuntime, epoch)) return;
  if (rollingReplayRecorder.terminalReached) rollingReplayRecorder.cancel();
  if (!rollingReplay?.checked || rollingReplayRecorder.recording || replayDebuggerChanges || reloadInProgress() || replaySession.busy || !activeInput) return;
  const debuggerRevision = replayDebuggerRevision;
  const game = activeGame;
  const watch = game?.watch;
  const identity = replayIdentityStore.current;
  if (!game || !watch || game.runtime !== activeRuntime || !identity || identity.epoch !== epoch) return;
  const inputEvent = activeInput;
  const fingerprint = replayFingerprint;
  let replayIdentity: Awaited<ReturnType<typeof runtimeReplayProjectFingerprint>>;
  try {
    replayIdentity = await prepareRollingFingerprint(game, identity);
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") return;
    throw error;
  }
  if (!isCurrentRuntime(activeRuntime, epoch) || activeGame !== game || replayIdentityStore.current !== identity ||
    activeInput !== inputEvent || replaySession.busy || replayDebuggerRevision !== debuggerRevision || !replayIdentity.current()) return;
  const runtimeBytes = await snapshotRuntime(activeRuntime);
  if (
    !isCurrentRuntime(activeRuntime, epoch) ||
    activeInput !== inputEvent ||
    runtimeState(activeRuntime) !== "waitingInput" ||
    replayFingerprint !== fingerprint ||
    activeGame !== game || replayIdentityStore.current !== identity || !replayIdentity.current() ||
    rollingReplayRecorder.recording ||
    replayDebuggerChanges ||
    replayDebuggerRevision !== debuggerRevision ||
    reloadInProgress() ||
    replaySession.busy ||
    !rollingReplay?.checked
  )
    return;
  rollingReplayRecorder.start(
    replayIdentity.fingerprint,
    runtimeBytes,
    model.snapshot(),
    true,
    runtimeDebuggerBreakpoints(activeRuntime),
    runtimeReplaySharedMemoryNextHandle(activeRuntime),
    game.memoryOverlay,
    rollingResourceRefresh(game, watch, replayIdentity),
    captureReplayPrompt(),
  );
}

async function runReplay(
  activeRuntime: RuntimeController,
  fingerprint: string,
  document: ReplayDocument,
  epoch: number,
  signal: AbortSignal,
  importCurrent: () => boolean,
): Promise<void> {
  if (replaySession.playing) throw new Error("a replay is already running");
  if (!importCurrent()) throw new ReplayCancellationError();
  if (document.fingerprint !== fingerprint) {
    throw new Error("replay project fingerprint does not match. Use the original project, settings, extensions and resources.");
  }
  const ownsRuntime = () => isCurrentRuntime(activeRuntime, epoch);
  const assertCurrent = () => {
    signal.throwIfAborted();
    if (!ownsRuntime()) throw new Error("project changed during replay");
  };
  assertCurrent();
  const playback = replaySession.startPlayback(signal, document);
  const graphicsBackup = new ReplayGraphicsBackup();
  let setupPause: RuntimeSelectionPause | null = null;
  const resumeSetup = async (): Promise<void> => {
    const pause = setupPause;
    setupPause = null;
    await pause?.resume();
  };
  try {
    await runReplayTransaction(
      async () => {
        assertCurrent();
        const releaseTimer = holdRuntimeInputTimer(activeRuntime);
        try {
          const runtimeSnapshot = await snapshotRuntime(activeRuntime, signal);
          assertCurrent();
          const adapter = activeGame?.adapter;
          if (!adapter) throw new Error("project host is unavailable");
          const textBox = input ? {
            value: input.value,
            start: input.selectionStart,
            end: input.selectionEnd,
            direction: input.selectionDirection,
            activePosition: activeTextBoxPosition,
            pendingPosition: pendingTextBoxPosition,
          } : null;
          await graphicsBackup.capture(adapter, signal, assertCurrent);
          assertCurrent();
          return {
            rollbackRuntime: prepareRuntimeReplayRollback(activeRuntime, runtimeSnapshot, ownsRuntime),
            sharedMemoryNextHandle: runtimeReplaySharedMemoryNextHandle(activeRuntime),
            textBox,
            console: model.snapshot(),
            memoryOverlay: activeGame?.memoryOverlay ?? null,
            memoryOverlaySnapshot: snapshotReplayMemoryOverlay(activeGame?.memoryOverlay ?? null),
          };
        } catch (error) {
          if (ownsRuntime()) graphicsBackup.rollbackSetup(error);
          throw error;
        } finally {
          releaseTimer();
        }
      },
      async () => {
        assertCurrent();
        setupPause = pauseRuntimeForSelection(activeRuntime);
        await setupPause.ready;
        assertCurrent();
        restorePrompt(document.prompt);
        overrideRuntimeHostLine(activeRuntime, null);
        await abortable(restoreRuntime(activeRuntime, document.runtime), signal);
        assertCurrent();
        restoreRuntimeReplaySharedMemoryNextHandle(activeRuntime, document.sharedMemoryNextHandle);
        await abortable(configureRuntimeDebugger(activeRuntime, document.breakpoints), signal);
        assertCurrent();
        resetConsoleModel();
        restoreConsoleModel(document.console);
        renderConsole();
        await playback.run({
          input: () => activeInput,
          consoleText: () => model.logText(),
          resumeSetup,
          submit: (value) => submitReplayInput(activeRuntime, value),
          assertCurrent,
        });
      },
      async (previous) => {
        let overlayRestored = false;
        const restoreOverlay = () => {
          if (overlayRestored) return;
          overlayRestored = true;
          restoreReplayMemoryOverlay(previous.memoryOverlay, previous.memoryOverlaySnapshot);
        };
        try {
          if (!ownsRuntime()) return;
          if (replaySession.playback === playback) overrideRuntimeHostLine(activeRuntime, undefined);
          try {
            await previous.rollbackRuntime();
          } finally {
            try {
              if (ownsRuntime()) restoreRuntimeReplaySharedMemoryNextHandle(activeRuntime, previous.sharedMemoryNextHandle);
            } finally {
              try {
                restoreOverlay();
              } finally {
                if (ownsRuntime()) {
                  try {
                    graphicsBackup.rollback();
                  } finally {
                    if (input && previous.textBox) {
                      input.value = previous.textBox.value;
                      if (previous.textBox.start !== null && previous.textBox.end !== null) {
                        input.setSelectionRange(previous.textBox.start, previous.textBox.end, previous.textBox.direction ?? "none");
                      }
                      activeTextBoxPosition = previous.textBox.activePosition;
                      pendingTextBoxPosition = previous.textBox.pendingPosition;
                      applyTextBoxPosition(activeTextBoxPosition);
                    }
                  }
                }
              }
            }
          }
          if (!ownsRuntime()) return;
          restoreConsoleModel(previous.console);
          renderConsole();
        } finally {
          try {
            restoreOverlay();
          } finally {
            graphicsBackup.commit();
          }
        }
      },
    );
  } finally {
    try {
      await resumeSetup().finally(() => graphicsBackup.commit());
    } finally {
      replaySession.endPlayback(playback);
      if (ownsRuntime() && replaySession.owns(signal)) {
        renderConsole();
        scheduleHotReloadCheck();
      }
      if (ownsRuntime()) await editor.restoreDebugger().catch(() => undefined);
    }
  }
}

async function redactedDiagnostics(activeRuntime: RuntimeController, fingerprint: string): Promise<unknown> {
  const inspection = await activeRuntime.inspect();
  return createRedactedDiagnostics(inspection, model.snapshot(), {
    build: __BRERA_CORE_HASH__,
    protocol: PROTOCOL_VERSION,
    projectFingerprint: fingerprint,
    runtimeState: runtimeState(activeRuntime),
    input: activeInput
      ? { kind: activeInput.kind, generation: String(activeInput.generation), acceptsValue: activeInput.acceptInput }
      : null,
    recentReplay: {
      enabled: rollingReplay?.checked ?? false,
      steps: rollingReplayRecorder.stepCount,
      bytes: rollingReplayRecorder.byteLength,
    },
  });
}

async function submitReplayInput(activeRuntime: RuntimeController, input: ReplayInput): Promise<void> {
  if (input.type === "timeout") return;
  if (input.countdown !== undefined &&
    (!activeInput?.displayTimeRemain || !inputCountdown.restore(input.countdown))) {
    throw new Error("replay countdown does not match the current input");
  }
  if (input.type === "value" && input.clearDraft === false) beginInputSubmission();
  else if (input.type === "value" || input.type === "mouse" || input.type === "hotkey") beginValueSubmission();
  else beginInputSubmission();
  switch (input.type) {
    case "value":
      await activeRuntime.submitInput(input.value, input.echo ?? false, {
        messageSkip: input.messageSkip ?? false,
      });
      return;
    case "mouse":
      if (!(await submitMouseInput(activeRuntime, input.value, input.mouse))) throw new Error("replay mouse input was rejected");
      return;
    case "primitive":
      await submitPrimitiveInput(activeRuntime, input.value);
      return;
    case "hotkey":
      if (!(await submitHotkeyInput(activeRuntime, input.value))) throw new Error("replay hotkey input was rejected");
      return;
    case "macroSkipClear":
      throw new Error("replay macro control cannot be submitted as input");
  }
}

function applyConsoleLimit(): void {
  const limit = consoleLimit();
  renderer?.setLimit(limit);
  islandRenderer?.setLimit(limit);
}

function consoleLimit(): number {
  const value = Number(maxConsoleLines?.value ?? 2_000);
  return Number.isSafeInteger(value) && value >= 0 ? value : 2_000;
}

declare global {
  interface Window {
    showDirectoryPicker?: (options?: {
      mode?: "read" | "readwrite";
      id?: string;
    }) => Promise<FileSystemDirectoryHandle>;
  }

  interface FileSystemWritableFileStream extends WritableStream {
    write(data: BufferSource | Blob | string): Promise<void>;
    close(): Promise<void>;
  }
}
