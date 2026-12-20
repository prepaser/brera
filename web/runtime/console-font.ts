import { readSettingsStrict, cacheImmutableNativeSettingsBuffer, updateSettings } from "./settings-store.js";

const KEY = "console-font";
const MAX_BYTES = 16 * 1024 * 1024;
const USER_FAMILY = "Brera User Font";
type Mode = "game" | "builtin" | "system" | "file";
interface Preference {
  mode: Mode;
  name: string;
  force?: boolean;
  file?: { name: string; data: ArrayBuffer };
}

export function createConsoleFontController(onChange: () => void): { ready: Promise<void> } {
  const mode = document.querySelector<HTMLSelectElement>("#setting-console-font");
  const name = document.querySelector<HTMLInputElement>("#setting-console-font-name");
  const force = document.querySelector<HTMLInputElement>("#setting-console-font-force");
  const file = document.querySelector<HTMLInputElement>("#setting-console-font-file");
  const clear = document.querySelector<HTMLButtonElement>("#clear-console-font-file");
  const status = document.querySelector<HTMLElement>("#console-font-status");
  let preference: Preference = { mode: "game", name: "" };
  let face: FontFace | null = null;
  let revision = 0;
  let restoreState: "pending" | "ready" | "failed" = "pending";
  let restorePromise: Promise<void> | null = null;

  const message = (text: string): void => { if (status) status.textContent = text; };
  const controls = (): void => {
    if (mode) mode.value = preference.mode;
    if (name) name.value = preference.name;
    if (force) {
      force.checked = preference.force === true;
      force.disabled = preference.mode === "game";
    }
    const nameField = document.querySelector<HTMLElement>("#console-font-name-field");
    const fileField = document.querySelector<HTMLElement>("#console-font-file-field");
    if (nameField) nameField.hidden = preference.mode !== "system";
    if (fileField) fileField.hidden = preference.mode !== "file" && !preference.file;
    if (clear) clear.hidden = !preference.file;
    const savedFile = document.querySelector<HTMLElement>("#console-font-file-name");
    if (savedFile) savedFile.textContent = preference.file ? `Saved file: ${preference.file.name}` : "";
  };
  const family = (): string | null => {
    if (preference.mode === "builtin") return '"Brera Era Mono", ui-monospace, monospace';
    if (preference.mode === "file" && face) return `"${USER_FAMILY}", "Brera Era Mono", ui-monospace, monospace`;
    if (preference.mode === "system" && preference.name) return `${cssFamily(preference.name)}, "Brera Era Mono", ui-monospace, monospace`;
    return null;
  };
  const apply = (): void => {
    const consoles = [...document.querySelectorAll<HTMLElement>("#console, #console-island")];
    const pinned = consoles.filter(element => element.scrollHeight - element.scrollTop - element.clientHeight <= 4);
    const value = family();
    for (const element of [document.documentElement, document.querySelector<HTMLElement>("#console")]) {
      if (value) element?.style.setProperty("--brera-font-override", value);
      else element?.style.removeProperty("--brera-font-override");
      if (value && preference.force) element?.style.setProperty("--brera-font-force", value);
      else element?.style.removeProperty("--brera-font-force");
    }
    controls();
    onChange();
    for (const element of pinned) element.scrollTop = element.scrollHeight;
    message(preference.mode === "file"
      ? (preference.file ? `Using ${preference.file.name}` : "Choose a font file (up to 16 MiB).")
      : preference.mode === "system"
        ? (preference.name ? `Requested: ${preference.name}. Unavailable glyphs use fallback fonts.` : "Enter a font family name.")
        : preference.mode === "builtin" ? "Using Brera Era Mono." : "Using the game's fonts.");
  };
  const persist = (token: number, patch: { [P in keyof Preference]?: Preference[P] | undefined }): void => {
    if (restoreState !== "ready") return;
    void updateSettings<Preference>(KEY, stored => {
      const next: Preference = { mode: "game", name: "", ...stored };
      if (patch.mode !== undefined) next.mode = patch.mode;
      if (patch.name !== undefined) next.name = patch.name;
      if (patch.force !== undefined) next.force = patch.force;
      if ("file" in patch) {
        if (patch.file) next.file = patch.file;
        else {
          delete next.file;
          if (next.mode === "file") next.mode = "game";
        }
      }
      return next;
    }).catch(() => {
      if (token === revision) message("Applied for this session; font settings could not be saved.");
    });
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
  const select = async (): Promise<void> => {
    const requested = mode?.value ?? "game";
    const nextName = name?.value.trim() ?? "";
    if (!isMode(requested) || nextName.length > 128 || /[\x00-\x1f\x7f]/u.test(nextName)) {
      controls();
      message("Enter a valid font family name (up to 128 characters).");
      return;
    }
    if (!await ensureRestored()) { controls(); return; }
    const token = ++revision;
    try {
      let loaded: FontFace | null = null;
      if (requested === "file" && preference.file && !face) {
        message("Loading saved font...");
        loaded = await new FontFace(USER_FAMILY, preference.file.data.slice(0)).load();
      }
      if (requested === "builtin" || (requested === "system" && nextName)) {
        await document.fonts.load(`18px ${cssFamily(requested === "builtin" ? "Brera Era Mono" : nextName)}`);
      }
      if (token !== revision) return;
      if (loaded) { document.fonts.add(loaded); face = loaded; }
      if (requested !== "file" && face) { document.fonts.delete(face); face = null; }
      preference = { ...preference, mode: requested, name: nextName };
      apply();
      persist(token, { mode: requested, name: nextName });
    } catch {
      if (token !== revision) return;
      controls();
      message("The font could not be loaded; the previous selection is unchanged.");
    }
  };
  mode?.addEventListener("change", () => { void select(); });
  force?.addEventListener("change", () => { void (async () => {
    const checked = force.checked;
    if (!await ensureRestored()) { controls(); return; }
    const token = ++revision;
    preference = { ...preference, force: checked };
    apply();
    persist(token, { force: checked });
  })(); });
  name?.addEventListener("change", () => { void select(); });
  name?.addEventListener("input", () => { revision += 1; });
  name?.addEventListener("keydown", event => {
    if (event.key === "Enter") { event.preventDefault(); void select(); }
  });
  file?.addEventListener("change", () => {
    const selected = file.files?.[0];
    file.value = "";
    if (!selected) return;
    let token = revision;
    void (async () => {
      try {
        if (!await ensureRestored()) { controls(); return; }
        token = ++revision;
        if (!/\.(ttf|otf|woff|woff2)$/iu.test(selected.name) || selected.size === 0 || selected.size > MAX_BYTES) {
          throw new Error("Choose a TTF, OTF, WOFF or WOFF2 file of up to 16 MiB.");
        }
        message("Loading font file...");
        const data = await selected.arrayBuffer();
        if (data.byteLength === 0 || data.byteLength > MAX_BYTES) throw new Error("Invalid font size");
        const loaded = await new FontFace(USER_FAMILY, data.slice(0)).load();
        if (token !== revision) return;
        document.fonts.add(loaded);
        if (face) document.fonts.delete(face);
        face = loaded;
        cacheImmutableNativeSettingsBuffer(data);
        preference = { ...preference, mode: "file", file: { name: selected.name, data } };
        apply();
        persist(token, { mode: "file", file: preference.file });
      } catch {
        if (token !== revision) return;
        controls();
        message("Font file could not be loaded. Use a valid TTF, OTF, WOFF or WOFF2 file up to 16 MiB; the previous font is unchanged.");
      }
    })();
  });
  clear?.addEventListener("click", () => { void (async () => {
    if (!await ensureRestored()) { controls(); return; }
    const token = ++revision;
    if (face) document.fonts.delete(face);
    face = null;
    preference = { ...preference, mode: preference.mode === "file" ? "game" : preference.mode };
    delete preference.file;
    apply();
    persist(token, { file: undefined });
  })(); });
  async function restoreInternal(): Promise<void> {
    const token = revision;
    let stored: Preference | null;
    try {
      stored = await readSettingsStrict<Preference>(KEY);
    } catch {
      restoreState = "failed";
      return;
    }
    if (token !== revision) return;
    if (!stored || !isMode(stored.mode) || typeof stored.name !== "string"
      || stored.name.length > 128 || /[\x00-\x1f\x7f]/u.test(stored.name)) {
      restoreState = "ready";
      return;
    }
    try {
      let loaded: FontFace | null = null;
      if (stored.file) {
        if (typeof stored.file.name !== "string" || !(stored.file.data instanceof ArrayBuffer)
          || stored.file.data.byteLength === 0 || stored.file.data.byteLength > MAX_BYTES) throw new Error("Invalid stored font");
        cacheImmutableNativeSettingsBuffer(stored.file.data);
      }
      restoreState = "ready";
      preference = { ...stored, force: stored.force === true };
      controls();
      if (stored.mode === "file" && stored.file) {
        message("Loading saved font...");
        loaded = await new FontFace(USER_FAMILY, stored.file.data.slice(0)).load();
      }
      if (token !== revision) return;
      if (loaded) document.fonts.add(loaded);
      face = loaded;
      apply();
    } catch {
      if (token !== revision) return;
      preference = { mode: "game", name: stored.name, force: stored.force === true };
      apply();
      persist(token, { mode: "game", file: undefined });
      message("Saved font could not be loaded and was cleared. Using the game's fonts.");
    }
  }
  controls();
  return { ready: restore() };
}

function isMode(value: string): value is Mode {
  return ["game", "builtin", "system", "file"].includes(value);
}

function cssFamily(name: string): string {
  return ["serif", "sans-serif", "monospace", "system-ui", "ui-monospace"].includes(name.toLowerCase())
    ? name.toLowerCase() : JSON.stringify(name);
}
