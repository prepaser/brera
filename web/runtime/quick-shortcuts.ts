import { readSettingsStrict, SKIP_SETTINGS_UPDATE, updateSettings } from "./settings-store.js";

type Action = "save" | "load";
interface Shortcut {
  code: string;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}
type Bindings = Record<Action, Shortcut | null>;
const STORAGE_KEY = "quick-shortcuts";
const ACTIONS: readonly Action[] = ["save", "load"];
const FUNCTION_KEY = /^F(?:[1-9]|1\d|2[0-4])$/;
const KEY_CODE = /^(?:Key[A-Z]|Digit\d|Numpad\d|F(?:[1-9]|1\d|2[0-4])|Arrow(?:Up|Down|Left|Right)|Home|End|PageUp|PageDown|Insert|Delete|Backspace|Enter|Space|Backquote|Minus|Equal|BracketLeft|BracketRight|Backslash|Semicolon|Quote|Comma|Period|Slash)$/;

export function createQuickShortcuts(options: {
  save: HTMLButtonElement | null;
  load: HTMLButtonElement | null;
  canRun: () => boolean;
}): { ready: Promise<void> } {
  const fields: Record<Action, HTMLInputElement | null> = {
    save: document.querySelector("#setting-quick-save-shortcut"),
    load: document.querySelector("#setting-quick-load-shortcut"),
  };
  const status = document.querySelector<HTMLElement>("#quick-shortcut-status");
  let bindings = storedBindings(null);
  let ready = false;
  let revision = 0;
  let restoreState: "pending" | "ready" | "failed" = "pending";
  let restorePromise: Promise<void> | null = null;
  const consumedKeys = new Set<string>();
  const edits = new Map<Action, { revision: number; shortcut: Shortcut | null }>();
  let changes = Promise.resolve();
  const announce = (message: string) => { if (status) status.textContent = message; };
  const render = () => {
    for (const action of ACTIONS) {
      const field = fields[action];
      if (field) field.value = bindings[action] ? label(bindings[action]) : "";
      const button = options[action];
      if (button) {
        const shortcut = bindings[action];
        button.title = `Quick ${action}${shortcut ? ` (${label(shortcut)})` : ""}`;
        if (shortcut) button.setAttribute("aria-keyshortcuts", ariaLabel(shortcut));
        else button.removeAttribute("aria-keyshortcuts");
      }
    }
  };
  const restore = (): Promise<void> => {
    if (restoreState === "pending" && restorePromise) return restorePromise;
    const operation = restoreInternal();
    restorePromise = operation;
    void operation.finally(() => {
      if (restorePromise === operation) restorePromise = null;
    }).catch(() => undefined);
    return operation;
  };
  const ensureRestored = async (): Promise<boolean> => {
    if (restorePromise) await restorePromise;
    if (restoreState !== "ready") await restore();
    return restoreState === "ready";
  };
  const change = async (action: Action, shortcut: Shortcut | null): Promise<void> => {
    const currentRevision = ++revision;
    announce(shortcut ? `Quick ${action}: ${label(shortcut)}` : `Quick ${action} shortcut cleared.`);
    if (!await ensureRestored()) {
      render();
      return;
    }
    const candidate = { ...bindings, [action]: shortcut };
    if (edits.has(action === "save" ? "load" : "save") && equal(candidate.save, candidate.load)) {
      render();
      announce(`Already assigned to Quick ${action === "save" ? "load" : "save"}. Choose a different shortcut.`);
      return;
    }
    if (!equal(candidate.save, candidate.load)) bindings = candidate;
    edits.set(action, { revision: currentRevision, shortcut });
    render();
    const previous = changes;
    changes = updateSettings<Partial<Bindings>>(STORAGE_KEY, async stored => {
      await previous;
      const next = { ...storedBindings(stored), [action]: shortcut };
      if (equal(next.save, next.load)) return SKIP_SETTINGS_UPDATE;
      return next;
    }).then(stored => {
      const latest = storedBindings(stored);
      const conflict = shortcut === null ? latest[action] !== null : !equal(latest[action], shortcut);
      if (edits.get(action)?.revision === currentRevision) edits.delete(action);
      bindings = latest;
      for (const [pendingAction, edit] of edits) {
        const candidate = { ...bindings, [pendingAction]: edit.shortcut };
        if (!equal(candidate.save, candidate.load)) bindings = candidate;
      }
      render();
      if (conflict && revision === currentRevision) {
        fields[action]?.setAttribute("aria-invalid", "true");
        announce(`Already assigned to Quick ${action === "save" ? "load" : "save"}. Choose a different shortcut.`);
      }
    }).catch(() => {
      if (edits.get(action)?.revision === currentRevision) edits.delete(action);
      render();
      if (revision === currentRevision) {
        announce(equal(bindings[action], shortcut)
          ? "Shortcut changed for this session, but could not be saved."
          : "Shortcut could not be saved. The previous shortcut remains active.");
      }
    });
  };
  for (const action of ACTIONS) {
    const field = fields[action];
    if (!field) continue;
    field.disabled = true;
    field.addEventListener("focus", () => {
      field.placeholder = "Press a shortcut…";
      field.select();
      announce("Press a function key or Ctrl/Alt/Meta with a key. Escape cancels; Backspace/Delete clears.");
    });
    field.addEventListener("blur", () => {
      field.placeholder = "Not set";
      field.removeAttribute("aria-invalid");
      render();
    });
  }
  document.addEventListener("keyup", event => {
    consumedKeys.delete(event.code || event.key);
  }, true);
  window.addEventListener("blur", () => consumedKeys.clear());
  document.addEventListener("keydown", (event) => {
    const key = event.code || event.key;
    if (consumedKeys.has(key)) { consume(event); return; }
    const recording = ACTIONS.find(action => event.target === fields[action]);
    if (recording) {
      if (event.key === "Tab") return;
      consumedKeys.add(key);
      consume(event);
      if (!ready || event.repeat || event.isComposing || event.keyCode === 229) return;
      const field = fields[recording];
      if (event.key === "Escape") { field?.blur(); return; }
      if (!event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey &&
        (event.key === "Backspace" || event.key === "Delete")) {
        void change(recording, null);
        field?.blur();
        return;
      }
      if (["Control", "Shift", "Alt", "Meta", "AltGraph"].includes(event.key)) return;
      const shortcut = fromEvent(event);
      if (!validShortcut(shortcut) || event.getModifierState("AltGraph")) {
        field?.setAttribute("aria-invalid", "true");
        announce("Use a function key or Ctrl/Alt/Meta with a key; plain typing keys cannot be assigned.");
        return;
      }
      const other = recording === "save" ? "load" : "save";
      if (edits.has(other) && equal(shortcut, bindings[other])) {
        field?.setAttribute("aria-invalid", "true");
        announce(`Already assigned to Quick ${other}. Choose a different shortcut.`);
        return;
      }
      void change(recording, shortcut);
      field?.blur();
      return;
    }
    if (!ready || event.defaultPrevented || event.isComposing || event.keyCode === 229 ||
      event.getModifierState("AltGraph") || !options.canRun()) return;
    const target = event.target;
    if (target instanceof Element && target.closest("input, textarea, select, [contenteditable], #extension-panel, .extension-dialog") &&
      target.id !== "command-input") return;
    const shortcut = fromEvent(event);
    const action = ACTIONS.find(action => equal(shortcut, bindings[action]));
    if (!action) return;
    consumedKeys.add(key);
    consume(event);
    const button = options[action];
    if (!event.repeat && button && !button.disabled && !button.hidden) button.click();
  }, true);
  async function restoreInternal(): Promise<void> {
    let stored: Partial<Bindings> | null;
    try {
      stored = await readSettingsStrict<Partial<Bindings>>(STORAGE_KEY);
    } catch {
      restoreState = "failed";
      ready = true;
      render();
      for (const field of Object.values(fields)) if (field) field.disabled = false;
      return;
    }
    bindings = storedBindings(stored);
    for (const [action, edit] of edits) bindings[action] = edit.shortcut;
    restoreState = "ready";
    ready = true;
    render();
    for (const field of Object.values(fields)) if (field) field.disabled = false;
  }
  return { ready: restore() };
}

function storedBindings(stored: Partial<Bindings> | null): Bindings {
  const bindings: Bindings = {
    save: { code: "F8", ctrl: false, alt: false, shift: false, meta: false },
    load: { code: "F9", ctrl: false, alt: false, shift: false, meta: false },
  };
  if (stored && typeof stored === "object") {
    for (const action of ACTIONS) {
      if (Object.hasOwn(stored, action)) bindings[action] = validShortcut(stored[action]) ? stored[action] : null;
    }
    if (equal(bindings.save, bindings.load)) {
      if (validShortcut(stored.load) && !validShortcut(stored.save)) bindings.save = null;
      else bindings.load = null;
    }
  }
  return bindings;
}

function consume(event: KeyboardEvent): void {
  event.preventDefault();
  event.stopImmediatePropagation();
}

function fromEvent(event: KeyboardEvent): Shortcut {
  return { code: event.code, ctrl: event.ctrlKey, alt: event.altKey, shift: event.shiftKey, meta: event.metaKey };
}

function validShortcut(value: unknown): value is Shortcut {
  if (!value || typeof value !== "object") return false;
  const shortcut = value as Shortcut;
  return typeof shortcut.code === "string" && KEY_CODE.test(shortcut.code) &&
    [shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta].every(value => typeof value === "boolean") &&
    (FUNCTION_KEY.test(shortcut.code) || shortcut.ctrl || shortcut.alt || shortcut.meta);
}

function equal(left: Shortcut | null, right: Shortcut | null): boolean {
  return Boolean(left && right && left.code === right.code && left.ctrl === right.ctrl &&
    left.alt === right.alt && left.shift === right.shift && left.meta === right.meta);
}

function label(shortcut: Shortcut): string {
  return [shortcut.ctrl && "Ctrl", shortcut.alt && "Alt", shortcut.shift && "Shift", shortcut.meta && "Meta",
    shortcut.code.replace(/^(Key|Digit)/, "")].filter(Boolean).join(" + ");
}

function ariaLabel(shortcut: Shortcut): string {
  return label(shortcut).replace(/^Ctrl/, "Control").replaceAll(" + ", "+");
}
