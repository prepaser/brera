import { flushSettingsWrites, nativeSettingsAvailable, readSettingsStrict, SKIP_SETTINGS_UPDATE, updateSettings } from "./settings-store.js";

interface SettingsElements {
  readonly quickMode: HTMLSelectElement | null;
  readonly memoryOnly: HTMLInputElement | null;
  readonly launchTimings?: HTMLInputElement | null;
  readonly debugMode: HTMLInputElement | null;
  readonly jitEnabled?: HTMLInputElement | null;
  readonly maxConsoleLines: HTMLInputElement | null;
  readonly maximizeConsoleHeight: HTMLInputElement | null;
  readonly showConsoleSize: HTMLInputElement | null;
  readonly rollingReplay: HTMLInputElement | null;
  readonly hotReloadSetting: HTMLInputElement | null;
  readonly hotReloadPoll: HTMLInputElement | null;
  readonly localResourcePoll?: HTMLInputElement | null;
  readonly keyboardMacros?: HTMLInputElement | null;
  readonly clickEmptyString?: HTMLInputElement | null;
}

interface SettingsCallbacks {
  readonly applyConsoleLimit: () => void;
  readonly applyInputBarState: () => void;
  readonly applyConsoleHeightMode: () => void;
  readonly applyConsoleSizeVisibility: () => void;
  readonly consoleLimit: () => number;
  readonly getInputCollapsed: () => boolean;
  readonly setInputCollapsed: (value: boolean) => void;
  readonly storageStatus?: (message: string) => void;
}

interface StoredSettings {
  savedAt?: number;
  pending?: StoredSettings;
  acknowledgedLocal?: string;
  quickSaveMode?: string;
  memoryOnly?: boolean;
  launchTimings?: boolean;
  debugMode?: boolean;
  jitEnabled?: boolean;
  maxConsoleLines?: number;
  rollingReplay?: boolean;
  hotReload?: boolean;
  hotReloadPoll?: number;
  localResourcePoll?: number;
  inputCollapsed?: boolean;
  maximizeConsoleHeight?: boolean;
  showConsoleSize?: boolean;
  keyboardMacros?: boolean;
  clickEmptyString?: boolean;
}

export interface SettingsController {
  restore(): Promise<void>;
  persist(): Promise<void>;
  flush(): Promise<void>;
  disableUnavailable(): void;
}

const SETTINGS_KEY = "brera.settings";
const SETTINGS_FIELDS = [
  "quickSaveMode",
  "memoryOnly",
  "launchTimings",
  "debugMode",
  "jitEnabled",
  "maxConsoleLines",
  "rollingReplay",
  "hotReload",
  "hotReloadPoll",
  "localResourcePoll",
  "inputCollapsed",
  "maximizeConsoleHeight",
  "showConsoleSize",
  "keyboardMacros",
  "clickEmptyString",
] as const satisfies readonly (keyof StoredSettings)[];

export function createSettingsController(
  elements: SettingsElements,
  callbacks: SettingsCallbacks,
): SettingsController {
  let settingsRevision = 0;
  let lastKnownSavedAt = 0;
  let restored = false;
  let restorePromise: Promise<void> | null = null;
  let restoreStarted = false;
  let lastRequested = currentSettings();
  let pendingChanges: StoredSettings = {};

  return {
    restore,
    persist,
    async flush() {
      await flushSettingsWrites();
      if (nativeSettingsAvailable() && Object.keys(pendingChanges).length) await persist(true);
    },
    disableUnavailable,
  };

  function restore(): Promise<void> {
    if (restorePromise) return restorePromise;
    if (restored) {
      restored = false;
      lastRequested = currentSettings();
    }
    restoreStarted = true;
    const operation = restoreInternal();
    restorePromise = operation;
    void operation.finally(() => {
      if (restorePromise === operation) restorePromise = null;
    }).catch(() => undefined);
    return operation;
  }

  async function restoreInternal(): Promise<void> {
    let stored: StoredSettings | null;
    if (nativeSettingsAvailable()) {
      try {
        stored = asStoredSettings(await readSettingsStrict<unknown>());
      } catch {
        callbacks.storageStatus?.("Settings could not be loaded. Change a setting to retry.");
        return;
      }
    } else {
      const local = readLocalSettingsResult();
      let indexed: StoredSettings | null = null;
      let indexedFailed = false;
      try {
        const value = await readSettingsStrict<unknown>();
        indexed = asStoredSettings(value);
        indexedFailed = value !== null && !indexed;
      } catch {
        indexedFailed = true;
      }
      if (indexedFailed && !indexed && !local.value) {
        callbacks.storageStatus?.("Settings could not be loaded. Change a setting to retry.");
        return;
      }
      stored = chooseBrowserSettings(local.value, indexed);
      if (local.value?.pending && indexed?.acknowledgedLocal !== JSON.stringify(local.value)) {
        stored = { ...stored, ...local.value.pending };
        if (!indexedFailed) {
          try {
            const recovered = await reconcileBrowserSettings({});
            stored = recovered;
          } catch {
            // Retain the local pending edits for the next restore or save.
          }
        }
      }
    }
    applyStoredSettings({ ...stored, ...pendingChanges });
    lastRequested = currentSettings();
    restored = true;
    callbacks.storageStatus?.("");
  }

  function applyStoredSettings(stored: StoredSettings): void {
    const savedAt = validSavedAt(stored);
    if (savedAt !== null) lastKnownSavedAt = Math.max(lastKnownSavedAt, savedAt);
    if (
      elements.quickMode &&
      ["auto", "project", "session", "browser"].includes(
        stored.quickSaveMode ?? "",
      )
    ) {
      elements.quickMode.value = stored.quickSaveMode ?? "auto";
    }
    if (elements.rollingReplay && typeof stored.rollingReplay === "boolean") {
      elements.rollingReplay.checked = stored.rollingReplay;
    }
    if (elements.hotReloadSetting && typeof stored.hotReload === "boolean") {
      elements.hotReloadSetting.checked = stored.hotReload;
    }
    if (
      elements.hotReloadPoll &&
      Number.isFinite(stored.hotReloadPoll) &&
      (stored.hotReloadPoll ?? 0) >= 1 &&
      (stored.hotReloadPoll ?? 0) <= 120
    ) {
      elements.hotReloadPoll.value = String(stored.hotReloadPoll);
    }
    if (elements.localResourcePoll && typeof stored.localResourcePoll === "number" &&
      Number.isInteger(stored.localResourcePoll) && stored.localResourcePoll >= 1 && stored.localResourcePoll <= 600) {
      elements.localResourcePoll.value = String(stored.localResourcePoll);
    }
    if (elements.memoryOnly && typeof stored.memoryOnly === "boolean") {
      elements.memoryOnly.checked = stored.memoryOnly;
    }
    if (typeof stored.inputCollapsed === "boolean") {
      callbacks.setInputCollapsed(stored.inputCollapsed);
    }
    if (
      elements.maximizeConsoleHeight &&
      typeof stored.maximizeConsoleHeight === "boolean"
    ) {
      elements.maximizeConsoleHeight.checked = stored.maximizeConsoleHeight;
    }
    if (elements.showConsoleSize && typeof stored.showConsoleSize === "boolean") {
      elements.showConsoleSize.checked = stored.showConsoleSize;
    }
    if (elements.launchTimings && typeof stored.launchTimings === "boolean") {
      elements.launchTimings.checked = stored.launchTimings;
    }
    if (elements.debugMode && typeof stored.debugMode === "boolean") {
      elements.debugMode.checked = stored.debugMode;
    }
    if (elements.jitEnabled && typeof stored.jitEnabled === "boolean") {
      elements.jitEnabled.checked = stored.jitEnabled;
    }
    if (elements.keyboardMacros && typeof stored.keyboardMacros === "boolean") {
      elements.keyboardMacros.checked = stored.keyboardMacros;
    }
    if (elements.clickEmptyString && typeof stored.clickEmptyString === "boolean") {
      elements.clickEmptyString.checked = stored.clickEmptyString;
    }
    if (
      elements.maxConsoleLines &&
      Number.isSafeInteger(stored.maxConsoleLines) &&
      (stored.maxConsoleLines ?? -1) >= 0
    ) {
      elements.maxConsoleLines.value = String(stored.maxConsoleLines);
    }
    callbacks.applyConsoleLimit();
    callbacks.applyInputBarState();
    callbacks.applyConsoleHeightMode();
    callbacks.applyConsoleSizeVisibility();
  }

  async function persist(throwOnError = false): Promise<void> {
    const revision = ++settingsRevision;
    let requested = currentSettings();
    if (!restored) {
      for (const key of SETTINGS_FIELDS) {
        if (!restoreStarted || requested[key] !== lastRequested[key]) {
          Object.assign(pendingChanges, { [key]: requested[key] });
        }
      }
      lastRequested = requested;
      await restore();
      if (revision !== settingsRevision) return;
      if (!restored) {
        if (!nativeSettingsAvailable() && saveLocalChanges(pendingChanges)) pendingChanges = {};
        return;
      }
      requested = currentSettings();
    }
    const changes: StoredSettings = { ...pendingChanges };
    for (const key of SETTINGS_FIELDS) {
      if (requested[key] !== lastRequested[key]) Object.assign(changes, { [key]: requested[key] });
    }
    lastRequested = requested;
    const native = nativeSettingsAvailable();
    if (native) {
      Object.assign(pendingChanges, changes);
      try {
        const persisted = await updateSettings<StoredSettings>("runtime", (current) => {
          if (revision !== settingsRevision) return SKIP_SETTINGS_UPDATE;
          const savedAt = nextSavedAt(current);
          return { ...current, ...changes, savedAt };
        });
        lastKnownSavedAt = Math.max(lastKnownSavedAt, persisted ? validSavedAt(persisted) ?? 0 : 0);
        if (revision === settingsRevision) {
          pendingChanges = {};
          callbacks.storageStatus?.("");
        }
      } catch (error) {
        if (revision === settingsRevision) callbacks.storageStatus?.("Settings could not be saved. Change a setting to retry.");
        if (throwOnError) throw error;
      }
      return;
    }
    pendingChanges = {};
    const localSaved = saveLocalChanges(changes);
    let indexedSaved = false;
    try {
      await reconcileBrowserSettings(localSaved ? {} : changes);
      indexedSaved = true;
    } catch {
      if (!localSaved) Object.assign(pendingChanges, changes);
    }
    if (revision === settingsRevision) {
      callbacks.storageStatus?.(localSaved || indexedSaved ? "" : "Settings could not be saved. Change a setting to retry.");
    }
  }

  function saveLocalChanges(changes: StoredSettings): boolean {
    const local = readLocalSettingsResult();
    if (local.failed) return false;
    try {
      const pending = { ...local.value?.pending, ...changes };
      const value = { ...local.value, ...changes, pending, savedAt: nextSavedAt(local.value) };
      delete value.acknowledgedLocal;
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(value));
      return true;
    } catch {
      return false;
    }
  }

  function nextSavedAt(...values: (StoredSettings | null | undefined)[]): number {
    const latest = Math.max(lastKnownSavedAt, ...values.map((value) => value ? validSavedAt(value) ?? 0 : 0));
    lastKnownSavedAt = Math.min(Number.MAX_SAFE_INTEGER, Math.max(Date.now(), latest + 1));
    return lastKnownSavedAt;
  }

  async function reconcileBrowserSettings(changes: StoredSettings): Promise<StoredSettings> {
    let consumed = "";
    const persisted = await updateSettings<StoredSettings>("runtime", (current) => {
      const local = readLocalSettings();
      consumed = local ? JSON.stringify(local) : "";
      const base = local?.pending && current ? current : chooseBrowserSettings(local, current);
      const pending = { ...(current?.acknowledgedLocal === consumed ? undefined : local?.pending), ...changes };
      const value = { ...base, ...pending, savedAt: nextSavedAt(local, current) };
      delete value.pending;
      if (local?.pending) value.acknowledgedLocal = consumed;
      return value;
    });
    try {
      const existing = readLocalSettings();
      if ((existing ? JSON.stringify(existing) : "") === consumed) {
        const clean = { ...persisted };
        delete clean.acknowledgedLocal;
        localStorage.setItem(SETTINGS_KEY, JSON.stringify(clean));
      }
    } catch {
      // IndexedDB is authoritative when localStorage is unavailable.
    }
    return persisted;
  }

  function currentSettings(): StoredSettings {
    return {
      quickSaveMode: elements.quickMode?.value ?? "auto",
      memoryOnly: elements.memoryOnly?.checked ?? false,
      launchTimings: elements.launchTimings?.checked ?? false,
      debugMode: elements.debugMode?.checked ?? false,
      jitEnabled: elements.jitEnabled?.checked ?? false,
      maxConsoleLines: callbacks.consoleLimit(),
      rollingReplay: elements.rollingReplay?.checked ?? false,
      hotReload: elements.hotReloadSetting?.checked ?? false,
      hotReloadPoll: Number(elements.hotReloadPoll?.value ?? 5),
      ...(elements.localResourcePoll ? { localResourcePoll: elements.localResourcePoll.valueAsNumber || 30 } : {}),
      inputCollapsed: callbacks.getInputCollapsed(),
      maximizeConsoleHeight: elements.maximizeConsoleHeight?.checked ?? true,
      showConsoleSize: elements.showConsoleSize?.checked ?? false,
      keyboardMacros: elements.keyboardMacros?.checked ?? true,
      clickEmptyString: elements.clickEmptyString?.checked ?? true,
    };
  }

  function disableUnavailable(): void {
    for (const id of [
      "setting-auto-choice",
      "setting-touch-overlay",
      "setting-vm-yield-ms",
    ]) {
      const control = document.querySelector<
        HTMLInputElement | HTMLSelectElement
      >(`#${id}`);
      if (!control) continue;
      control.disabled = true;
      const field = control.closest<HTMLElement>(".settings-field") ?? control.parentElement;
      if (field) field.hidden = true;
    }
  }
}

function readLocalSettingsResult(): { value: StoredSettings | null; failed: boolean } {
  try {
    const value = localStorage.getItem(SETTINGS_KEY);
    if (value === null) return { value: null, failed: false };
    const stored = asStoredSettings(JSON.parse(value));
    return { value: stored, failed: !stored };
  } catch {
    return { value: null, failed: true };
  }
}

function readLocalSettings(): StoredSettings | null {
  return readLocalSettingsResult().value;
}

function asStoredSettings(value: unknown): StoredSettings | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as StoredSettings
    : null;
}

function validSavedAt(value: StoredSettings): number | null {
  const savedAt = value.savedAt;
  return typeof savedAt === "number" && Number.isSafeInteger(savedAt) && savedAt >= 0
    ? savedAt
    : null;
}

function chooseBrowserSettings(
  local: StoredSettings | null,
  indexed: StoredSettings | null,
): StoredSettings | null {
  if (!local) return indexed;
  if (!indexed) return local;
  const localSavedAt = validSavedAt(local);
  const indexedSavedAt = validSavedAt(indexed);
  if (localSavedAt !== null && indexedSavedAt !== null) {
    return localSavedAt > indexedSavedAt ? local : indexed;
  }
  if (localSavedAt !== null) return local;
  if (indexedSavedAt !== null) return indexed;
  return indexed;
}
