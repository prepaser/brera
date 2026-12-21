import type { ActiveGame } from "./active-game.js";
import { pauseRuntimeForSelection } from "./controller.js";
import { usesSaveFolder } from "./project-scan-policy.js";
import { ProjectFileStore } from "./project-file.js";
import type { QuickUi } from "./quick-ui.js";
import { exportSave, exportSaves, importSaves, listSaves } from "./save-transfer.js";
import { coordinateSessionOperation } from "./session-operations.js";
import { abortableHostWait } from "./runtime-helpers.js";
import { ZipPathConflict } from "./zip-provider.js";

export function downloadFile(data: Blob | Uint8Array, name: string): void {
  const blob = data instanceof Blob ? data : new Blob([Uint8Array.from(data).buffer], { type: "application/octet-stream" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = name;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function openSaveManager(game: ActiveGame<unknown, unknown>, memory: boolean, quick: QuickUi) {
  const dialog = document.querySelector<HTMLDialogElement>("#save-manager")!;
  if (dialog.open) return;
  const files = dialog.querySelector<HTMLElement>("#save-files")!;
  const target = dialog.querySelector<HTMLElement>("#save-target")!;
  const status = dialog.querySelector<HTMLElement>("[role=status]")!;
  const input = dialog.querySelector<HTMLInputElement>("#save-import")!;
  const quickInput = dialog.querySelector<HTMLInputElement>("#quick-import")!;
  const add = dialog.querySelector<HTMLButtonElement>("#save-import-button")!;
  const exportAll = dialog.querySelector<HTMLButtonElement>("#save-export-all")!;
  const close = dialog.querySelector<HTMLButtonElement>("#save-close")!;
  const store = new ProjectFileStore(game.provider, () => memory, game.memoryOverlay);
  const useSaveFolder = game.project.projectConfig?.useSaveFolder ?? usesSaveFolder(game.project.dataFiles ?? []);
  const canWrite = memory || game.provider.writable;
  const events = new AbortController();
  const { signal } = events;
  let busy = false;
  let recovering = false;

  function assertCurrent() {
    signal.throwIfAborted();
    if (!game.visible()) throw new Error("Game changed. Open save files again.");
  }

  async function run(action: () => Promise<void>, writing = false) {
    if (busy) return;
    busy = true;
    close.disabled = writing;
    const buttons = dialog.querySelectorAll<HTMLButtonElement>(".extension-body button");
    for (const button of buttons) button.disabled = true;
    status.textContent = "Working…";
    try {
      assertCurrent();
      await action();
    } catch (error) {
      if (!signal.aborted) status.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      if (!signal.aborted) {
        for (const button of buttons) button.disabled = false;
        close.disabled = false;
        exportAll.disabled = recovering || !files.childElementCount;
        add.disabled = recovering || !canWrite;
      }
      busy = false;
    }
  }

  function transfer(action: () => Promise<void>, writing = false) {
    return run(async () => {
      const pause = pauseRuntimeForSelection(game.runtime);
      try {
        if (await abortableHostWait(pause.readyOrHost, signal) === "waitingHost") throw new Error("Wait for the current game operation to finish.");
        await coordinateSessionOperation(game.runtime, async () => {
          assertCurrent();
          await action();
        });
      } finally {
        await pause.resume();
      }
    }, writing);
  }

  function fileButton(path: string, read: () => Promise<Uint8Array>, source?: string) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = source ? `${path} (${source})` : path;
    button.addEventListener("click", () => void transfer(async () => {
      const data = await read();
      assertCurrent();
      downloadFile(data, path.split("/").at(-1)!);
      status.textContent = source ? `Exported ${path} from ${source}.` : `Exported ${path}`;
    }));
    files.append(button);
  }

  async function refresh() {
    recovering = false;
    try {
      const paths = await listSaves(store, signal);
      assertCurrent();
      files.replaceChildren();
      for (const path of paths) fileButton(path, () => exportSave(store, path, signal));
      if (!paths.length) files.textContent = "No game saves found.";
    } catch (error) {
      if (!(error instanceof ZipPathConflict)) throw error;
      const recovery = await error.provider.recoveryFiles(signal);
      assertCurrent();
      recovering = true;
      files.replaceChildren();
      for (const item of recovery) fileButton(item.path, item.read, item.source);
      throw new Error(`Save paths conflict. Export the listed files individually. ${error.message}`);
    }
  }

  function loadQuick(file: File) {
    if (!confirm("Load this quick save? It will replace the current session, including temporary files.")) return;
    dialog.close();
    void quick.loadFile(file);
  }

  add.addEventListener("click", () => input.click(), { signal });
  input.addEventListener("change", () => {
    const file = input.files?.[0];
    input.value = "";
    if (!file || !canWrite) return;
    if (/\.brq$/i.test(file.name)) return loadQuick(file);
    void transfer(async () => {
      const paths = await importSaves(store, file, {
        signal,
        useSaveFolder,
        confirmOverwrite: async conflicts => confirm(`Replace ${conflicts.length} existing save file(s)?\n${conflicts.slice(0, 6).join("\n")}${conflicts.length > 6 ? "\n…" : ""}`),
      });
      await refresh();
      status.textContent = `Imported ${paths.length === 1 ? paths[0] : paths.length + " files"}. Use the game's load menu to continue.`;
    }, true);
  }, { signal });
  exportAll.addEventListener("click", () => void transfer(async () => {
    const archive = await exportSaves(store, signal);
    assertCurrent();
    downloadFile(archive, `${game.projectName || "brera"}-saves.zip`);
    status.textContent = "Exported game saves as a ZIP.";
  }), { signal });

  dialog.querySelector("#quick-import-button")!.addEventListener("click", () => quickInput.click(), { signal });
  quickInput.addEventListener("change", () => {
    const file = quickInput.files?.[0];
    quickInput.value = "";
    if (file) loadQuick(file);
  }, { signal });
  dialog.querySelector("#quick-export")!.addEventListener("click", () => void run(async () => {
    const bytes = await quick.exportFile();
    if (!bytes) throw new Error("No quick save available in the selected storage.");
    assertCurrent();
    downloadFile(bytes, "brera_quick.brq");
    status.textContent = "Exported quick save.";
  }), { signal });
  dialog.addEventListener("cancel", event => { if (close.disabled) event.preventDefault(); }, { signal });
  dialog.addEventListener("close", () => {
    events.abort();
    files.replaceChildren();
  }, { once: true });

  const destination = memory ? "Temporary files only. Export before restarting."
    : canWrite ? `Game slots use ${useSaveFolder ? "sav/" : "the project root"}.` : "Read-only project. Enable Memory-only writes to import.";
  target.textContent = `${game.projectName} · ${destination}`;
  close.disabled = false;
  dialog.showModal();
  void run(async () => {
    await refresh();
    status.textContent = "";
  });
}
