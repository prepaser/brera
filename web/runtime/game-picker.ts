export function chooseGame(paths: readonly string[], signal: AbortSignal): Promise<string> {
  signal.throwIfAborted();
  const dialog = document.querySelector<HTMLDialogElement>("#game-picker")!;
  const filter = dialog.querySelector<HTMLInputElement>("#game-filter")!;
  const count = dialog.querySelector<HTMLElement>("#game-count")!;
  const list = dialog.querySelector<HTMLUListElement>("#game-list")!;
  const cancel = dialog.querySelector<HTMLButtonElement>("#cancel-picker")!;

  return new Promise((resolve, reject) => {
    const events = new AbortController();
    const options = { signal: events.signal };
    let buttons: HTMLButtonElement[] = [];
    let active = 0;

    const finish = (path?: string): void => {
      events.abort();
      signal.removeEventListener("abort", aborted);
      dialog.close();
      list.replaceChildren();
      if (path === undefined) reject(signal.reason ?? new DOMException("Game selection cancelled", "AbortError"));
      else resolve(path);
    };
    const aborted = (): void => finish();
    const highlight = (index: number): void => {
      buttons[active]!.dataset.active = "false";
      active = index;
      buttons[active]!.dataset.active = "true";
    };
    const render = (): void => {
      const query = filter.value.trim().toLowerCase();
      buttons = [];
      active = 0;
      const items = document.createDocumentFragment();
      for (const path of paths) {
        if (query && !path.toLowerCase().includes(query)) continue;
        const item = document.createElement("li");
        const button = document.createElement("button");
        button.type = "button";
        button.className = "game-choice";
        button.textContent = path;
        const index = buttons.length;
        buttons.push(button);
        button.dataset.active = String(index === 0);
        button.addEventListener("focus", () => highlight(index));
        button.addEventListener("click", () => finish(path), { once: true });
        item.append(button);
        items.append(item);
      }
      count.textContent = `${buttons.length} / ${paths.length} games`;
      if (!buttons.length) {
        const item = document.createElement("li");
        item.className = "game-list-empty";
        item.textContent = "No matches.";
        items.append(item);
      }
      list.replaceChildren(items);
      list.scrollTop = 0;
    };

    filter.value = "";
    render();
    filter.addEventListener("input", render, options);
    cancel.addEventListener("click", () => finish(), options);
    dialog.addEventListener("cancel", event => {
      event.preventDefault();
      finish();
    }, options);
    dialog.addEventListener("keydown", event => {
      event.stopPropagation();
      if (event.isComposing || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
      if (event.key === "Escape") {
        event.preventDefault();
        finish();
        return;
      }
      if (event.target !== filter && !(event.target instanceof Element && event.target.closest("#game-list"))) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        if (!buttons.length) return;
        event.preventDefault();
        highlight((active + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length);
        const button = buttons[active]!;
        button.scrollIntoView({ block: "nearest" });
        if (event.target !== filter) button.focus();
      } else if (event.key === "Enter" && event.target === filter) {
        event.preventDefault();
        buttons[active]?.click();
      }
    }, options);
    signal.addEventListener("abort", aborted, { once: true });
    try {
      dialog.showModal();
      filter.focus();
    } catch (error) {
      events.abort();
      signal.removeEventListener("abort", aborted);
      reject(error);
    }
  });
}
