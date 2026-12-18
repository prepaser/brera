import type { ExtensionManifest, LoadedExtensionSelection } from "./extension.js";
import { installedLibrary } from "./extension-manager.js";
import { app, extensionUrl, extensionUrlActions, extensionUrlMode } from "./dom.js";

const panel = document.querySelector<HTMLElement>("#extension-panel")!;
const picker = document.querySelector<HTMLElement>(".project-layout")!;
const toggle = document.querySelector<HTMLButtonElement>("#open-extensions")!;
const close = document.querySelector<HTMLButtonElement>("#close-extensions")!;
const manager = document.querySelector<HTMLDialogElement>("#extension-manager")!;
const list = document.querySelector<HTMLElement>("#extension-list")!;
const pending = document.querySelector<HTMLElement>("#extension-pending")!;
const next = document.querySelector<HTMLElement>("#extension-next")!;
const heading = document.querySelector<HTMLElement>("#extension-list-title")!;
const player = globalThis.__BRERA_LAUNCHER__ === true;
const wide = matchMedia("(min-width: 1280px)");
let docked: boolean | undefined;
let playing = false;
let loadedCount = 0;

function placePanel(): void {
  const show = playing && (docked ?? (loadedCount > 0 && wide.matches));
  const parent = show ? app! : picker;
  if (panel.parentElement !== parent) {
    parent.insertBefore(panel, show ? null : picker.querySelector(".project-launch"));
    panel.scrollTop = 0;
  }
  app?.classList.toggle("extensions-open", show);
  toggle.setAttribute("aria-expanded", String(show));
  toggle.classList.toggle("active", show);
}

export function setExtensionPanelOpen(open: boolean): void {
  if (!open && panel.contains(manager) && manager.open) manager.close();
  docked = open;
  placePanel();
  if (open) close.focus();
}

export function setExtensionPanelGame(visible: boolean, hasSources: boolean): void {
  playing = visible;
  toggle.hidden = !visible || (player && !hasSources);
  placePanel();
}

export function showExtensionUrl(show: boolean): void {
  if (!extensionUrlActions || !extensionUrlMode) return;
  extensionUrlActions.hidden = !show;
  extensionUrlMode.setAttribute("aria-expanded", String(show));
  if (show) extensionUrl?.focus();
}

export function bindExtensionPanel(actions: {
  open(): void;
  edit(id: string): void;
  addUrl(url: string): void;
}): void {
  if (player) panel.classList.add("player-extensions");
  wide.addEventListener("change", placePanel);
  toggle.addEventListener("click", () => {
    if (panel.parentElement === app) setExtensionPanelOpen(false);
    else actions.open();
  });
  close.addEventListener("click", () => {
    setExtensionPanelOpen(false);
    toggle.focus();
  });
  extensionUrlMode?.addEventListener("click", () => showExtensionUrl(Boolean(extensionUrlActions?.hidden)));
  extensionUrlActions?.addEventListener("submit", event => {
    event.preventDefault();
    if (extensionUrl?.value) actions.addUrl(extensionUrl.value);
  });
  panel.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing) return;
    if (!manager.open && extensionUrlActions?.hidden && !playing) return;
    event.stopPropagation();
    event.preventDefault();
    if (manager.open) {
      manager.querySelector<HTMLButtonElement>("#extension-cancel")?.click();
    } else if (extensionUrlActions && !extensionUrlActions.hidden) {
      showExtensionUrl(false);
      extensionUrlMode?.focus();
    } else close.click();
  });
  panel.addEventListener("click", event => {
    if (!(event.target instanceof Element)) return;
    const entry = event.target.closest<HTMLButtonElement>("button[data-package]");
    if (entry?.dataset.package && !app?.classList.contains("loading")) actions.edit(entry.dataset.package);
  });
}

function line(tag: "span" | "strong" | "small" | "p", value: string): HTMLElement {
  const node = document.createElement(tag);
  node.textContent = value;
  return node;
}

function showPackages(
  target: HTMLElement, manifests: readonly ExtensionManifest[], empty: string,
  origins?: ReadonlyMap<ExtensionManifest, string>,
): void {
  target.replaceChildren();
  if (!manifests.length) {
    target.append(line("p", empty));
    return;
  }
  for (const manifest of manifests) {
    const entry = document.createElement("button");
    entry.type = "button";
    entry.dataset.package = manifest.id;
    entry.className = "extension-entry";
    const text = document.createElement("span");
    text.append(line("strong", manifest.name));
    if (manifest.version) text.append(line("small", "v" + manifest.version));
    if (manifest.description && target === list) text.append(line("span", manifest.description));
    const origin = origins?.get(manifest);
    text.append(line("small", [origin, manifest.id].filter(Boolean).join(" · ")));
    const priority = line("span", String(manifest.priority));
    priority.prepend(line("small", "Priority"));
    entry.title = "Edit " + manifest.name;
    entry.append(text, priority);
    target.append(entry);
  }
}

export function renderExtensionPanel(
  loaded: LoadedExtensionSelection | null, selected: readonly ExtensionManifest[], hasGame: boolean, changed: boolean,
): void {
  const origins = new Map<ExtensionManifest, string>();
  for (const source of loaded?.sources ?? []) {
    const origin = source.automatic ? "Game" : installedLibrary(source.root) ? "ZIP"
      : source.root.kind === "local" || source.root.identity.startsWith("native-") ? "Folder" : "URL";
    for (const extension of source.extensions) origins.set(extension.manifest, origin);
  }
  loadedCount = loaded?.extensions.length ?? 0;
  toggle.textContent = loadedCount ? `Extensions (${loadedCount})` : "Extensions";
  const current = hasGame ? loaded?.extensions.map(item => item.manifest) ?? [] : selected;
  heading.textContent = (hasGame ? "Loaded" : "Selected") + (current.length ? " · " + current.length : "");
  showPackages(list, current, hasGame ? "No extensions loaded." : "No extensions selected.", origins);
  pending.hidden = !changed;
  if (changed) showPackages(next, selected, "No extensions on the next launch.");
  else next.replaceChildren();
}
