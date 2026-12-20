import { chooseGame } from "./game-picker.js";
import { inspectGameZip, installGameZip, listGameZips, removeGameZip, type GameZip } from "./zip-library.js";

export function zipGameName(game: GameZip): string {
  return game.prefix.split("/").at(-1) || game.name.replace(/\.zip$/i, "");
}

export function bindZipLibrary(options: {
  select: (game: GameZip) => Promise<void>;
  remove: (id: string) => Promise<void>;
}) {
  const dialog = document.querySelector<HTMLDialogElement>("#zip-library")!;
  const status = dialog.querySelector<HTMLElement>("[role=status]")!;
  const list = dialog.querySelector<HTMLElement>("#zip-games")!;
  const input = dialog.querySelector<HTMLInputElement>("#project-zip")!;
  const add = dialog.querySelector<HTMLButtonElement>("#zip-add")!;
  const folder = dialog.querySelector<HTMLButtonElement>("#zip-folder")!;
  const target = dialog.querySelector<HTMLElement>("#zip-target")!;
  let external: FileSystemDirectoryHandle | undefined;
  let update: GameZip | undefined;
  let operation: AbortController | undefined;

  function storage() {
    folder.hidden = !window.showDirectoryPicker;
    folder.textContent = external ? "Use browser storage" : "Choose save folder";
    target.textContent = external
      ? `New games will write to ${external.name}/. Use a dedicated folder for each game.`
      : "New games store saves in this browser. The original ZIP stays unchanged.";
  }

  async function run(message: string, action: (signal: AbortSignal) => Promise<void>) {
    if (operation) return;
    const controller = new AbortController();
    operation = controller;
    status.textContent = message;
    const buttons = dialog.querySelectorAll<HTMLButtonElement>(".extension-body button");
    for (const button of buttons) button.disabled = true;
    try {
      await action(controller.signal);
    } catch (error) {
      if (!controller.signal.aborted) {
        status.textContent = error instanceof DOMException && error.name === "AbortError" ? "" : String(error instanceof Error ? error.message : error);
      }
    } finally {
      if (operation === controller) {
        operation = undefined;
        for (const button of buttons) button.disabled = false;
      }
    }
  }

  async function select(game: GameZip) {
    dialog.close();
    await options.select(game);
  }

  function browse(game?: GameZip) {
    update = game;
    input.value = "";
    input.click();
  }

  async function refresh(signal: AbortSignal) {
    const games = await listGameZips();
    signal.throwIfAborted();
    status.textContent = "";
    list.replaceChildren();
    if (!games.length) list.textContent = "No ZIP games installed.";
    for (const game of games) {
      const row = document.createElement("div");
      row.className = "zip-game";
      const info = document.createElement("div");
      const title = document.createElement("strong");
      title.textContent = zipGameName(game);
      const detail = document.createElement("small");
      detail.textContent = [game.name, game.prefix, game.external?.name ?? "Browser storage"].filter(Boolean).join(" · ");
      info.append(title, detail);
      row.append(info);
      const button = (label: string, action: () => void) => {
        const el = document.createElement("button");
        el.type = "button";
        el.textContent = label;
        el.dataset.action = label.toLowerCase();
        el.addEventListener("click", action);
        row.append(el);
      };
      button("Select", () => void select(game));
      button("Update", () => browse(game));
      button("Remove", () => {
        if (!confirm(`Remove ${title.textContent} from the library? Saved files are kept.`)) return;
        void run("Removing game…", async signal => {
          await removeGameZip(game.id);
          await options.remove(game.id);
          await refresh(signal);
        });
      });
      list.append(row);
    }
  }

  folder.addEventListener("click", () => void run("", async signal => {
    const selected = external ? undefined : await window.showDirectoryPicker!({ mode: "readwrite", id: "brera-zip-saves" });
    signal.throwIfAborted();
    external = selected;
    storage();
  }));
  add.addEventListener("click", () => browse());
  input.addEventListener("change", () => {
    const file = input.files?.[0];
    if (!file) return;
    const current = update;
    update = undefined;
    input.value = "";
    void run(`Reading ${file.name}…`, async signal => {
      const inspected = await inspectGameZip(file, signal, percent => {
        if (!signal.aborted) status.textContent = `Reading ${file.name} · ${percent}%`;
      });
      const prefix = inspected.games.length > 1 ? await chooseGame(inspected.games, signal) : inspected.games[0]!;
      signal.throwIfAborted();
      if (current && !confirm(`Update ${zipGameName(current)} with ${file.name}? Saved files and changes will be kept.`)) {
        status.textContent = "";
        return;
      }
      status.textContent = "Storing game…";
      const game = await installGameZip(inspected, prefix, {
        ...(current ? { updateId: current.id } : external ? { external } : {}),
        signal,
      });
      signal.throwIfAborted();
      await select(game);
    });
  });
  dialog.addEventListener("close", () => {
    operation?.abort();
    operation = undefined;
    external = undefined;
    update = undefined;
    list.replaceChildren();
    for (const button of [add, folder]) button.disabled = false;
  });
  return () => {
    storage();
    dialog.showModal();
    void run("Opening library…", refresh);
  };
}
