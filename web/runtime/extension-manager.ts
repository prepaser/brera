import {
  comparePackageNames,
  discoverExtensionPackages,
  discoverEnabledManifests,
  validateExtensionSet,
  type ExtensionManifest,
  type ExtensionOverride,
  type ExtensionSource,
} from "./extension.js";
import { damagedExtensionFor, damagedExtensions, extensionLibrary, installExtensionZip, removeDamagedExtension, removeInstalledExtension } from "./extension-library.js";
import { compareUtf8 } from "./extension-patch.js";
import { persistentProviderIdentity, type FileProvider } from "./provider.js";
import { projectFingerprint } from "./replay.js";
import { readExtensionPreferences, writeExtensionPreferences } from "./extension-preferences.js";

type Overrides = Map<string, ExtensionOverride>;
type Package = { packagePath: string; manifest: ExtensionManifest };
interface ManagedSelection {
  sources: readonly ExtensionSource[];
  manifests: readonly ExtensionManifest[];
}
type Draft = {
  source: ExtensionSource;
  overrides: Overrides;
  packages: Package[];
  error: string;
};

export function installedLibrary(root: FileProvider): boolean {
  return root.identity === "extension-library";
}

async function preferencesKey(root: FileProvider): Promise<string> {
  return "extensions-" + await projectFingerprint(await persistentProviderIdentity(root.identity));
}

export async function configuredSource(
  root: FileProvider, signal: AbortSignal, label?: string, automatic?: boolean,
): Promise<ExtensionSource> {
  const entries = await readExtensionPreferences(await preferencesKey(root));
  const overrides: Overrides = new Map(entries);
  signal.throwIfAborted();
  if (installedLibrary(root)) {
    const paths = await root.list("", signal);
    for (const { path } of paths) if (!overrides.has(path)) overrides.set(path, { enabled: false });
  }
  return { root, overrides, ...(installedLibrary(root) && { frozen: true }), ...(label ? { label } : {}), ...(automatic ? { automatic } : {}) };
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, text: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
}

function packageDetails(manifest: ExtensionManifest): string {
  const dependencies = Object.entries(manifest.dependencies ?? {}).map(([id, version]) => `${id} ${version}`);
  return [
    manifest.id,
    ...(manifest.targets.join() === "*" ? [] : [`Targets ${manifest.targets.join(", ")}`]),
    ...(manifest.targetCodes ? [`Game code ${manifest.targetCodes.join(", ")}`] : []),
    ...(manifest.gameVersion ? [`Game version ${manifest.gameVersion}`] : []),
    ...(dependencies.length ? [`Requires ${dependencies.join(", ")}`] : []),
    ...(manifest.conflicts?.length ? [`Conflicts with ${manifest.conflicts.join(", ")}`] : []),
  ].join(" · ");
}

export async function manageExtensions(
  sources: readonly ExtensionSource[],
  signal: AbortSignal,
  validate: (manifests: readonly ExtensionManifest[]) => void,
  initialError = "",
  focusId?: string,
  context: readonly ExtensionSource[] = [],
): Promise<ManagedSelection | undefined> {
  signal.throwIfAborted();
  const dialog = document.querySelector<HTMLDialogElement>("#extension-manager")!;
  const orderPreview = dialog.querySelector<HTMLElement>(".package-order")!;
  const list = dialog.querySelector<HTMLElement>(".package-list")!;
  const notice = dialog.querySelector<HTMLElement>("[role=status]")!;
  const file = dialog.querySelector<HTMLInputElement>("#extension-zip")!;
  const apply = dialog.querySelector<HTMLButtonElement>("#extension-apply")!;
  const reset = dialog.querySelector<HTMLButtonElement>("#extension-reset")!;
  const cancel = dialog.querySelector<HTMLButtonElement>("#extension-cancel")!;
  const events = new AbortController();
  const options = { signal: AbortSignal.any([signal, events.signal]) };
  const drafts: Draft[] = sources.map(source => ({
    source, overrides: new Map(source.overrides), packages: [], error: "",
  }));
  let selected: ManagedSelection | undefined;
  let busy = false;

  const error = (message: string) => {
    notice.textContent = message;
    notice.classList.toggle("problem", Boolean(message));
  };
  const discover = async (draft: Draft) => {
    try {
      draft.packages = await discoverExtensionPackages(draft.source.root, options, draft.source.automatic);
      for (const { packagePath, manifest } of draft.packages) {
        const saved = draft.overrides.get(packagePath);
        if (saved?.id !== undefined && saved.id !== manifest.id) draft.overrides.delete(packagePath);
        if ((draft.source.frozen || installedLibrary(draft.source.root)) && !draft.overrides.has(packagePath)) draft.overrides.set(packagePath, { enabled: false });
      }
      draft.error = "";
    } catch (reason) {
      options.signal.throwIfAborted();
      draft.packages = [];
      draft.error = reason instanceof Error ? reason.message : String(reason);
    }
  };
  await Promise.all(drafts.map(discover));
  const contextual = await discoverEnabledManifests(context, options);
  signal.throwIfAborted();
  const priorityOf = (draft: Draft, pkg: Package) => draft.overrides.get(pkg.packagePath)?.priority ?? pkg.manifest.priority;
  const enabled = (draft: Draft, pkg: Package) => draft.overrides.get(pkg.packagePath)?.enabled ?? pkg.manifest.enabled;
  const compare = (a: { draft: Draft; pkg: Package }, b: { draft: Draft; pkg: Package }) =>
    priorityOf(a.draft, a.pkg) - priorityOf(b.draft, b.pkg) || comparePackageNames(a.pkg, b.pkg);
  const refresh = () => {
    const active = drafts.flatMap(draft => draft.packages.filter(pkg => enabled(draft, pkg))
      .map(pkg => ({ id: pkg.manifest.id, priority: priorityOf(draft, pkg) })));
    const ordered = [...contextual, ...active]
      .sort((a, b) => a.priority - b.priority || compareUtf8(a.id, b.id));
    orderPreview.hidden = ordered.length < 2;
    orderPreview.textContent = "Load order · " + ordered.map(({ id }) => id).join(" → ");
    apply.textContent = active.length ? `Use ${active.length} extension${active.length === 1 ? "" : "s"}` : "Use no extensions";
    apply.disabled = busy;
    reset.disabled = busy || !drafts.some(draft => draft.packages.length);
    cancel.disabled = busy;
    file.disabled = busy;
  };
  const run = async (work: () => Promise<void>) => {
    if (busy) return;
    busy = true;
    error("");
    list.inert = true;
    refresh();
    try { await work(); }
    catch (reason) {
      if (!events.signal.aborted) error(reason instanceof Error ? reason.message : String(reason));
    } finally {
      if (!events.signal.aborted) {
        busy = false;
        list.inert = false;
        refresh();
      }
    }
  };
  const reloadLibrary = async (draft: Draft) => {
    const root = await extensionLibrary();
    draft.source = { ...draft.source, root };
    await discover(draft);
    options.signal.throwIfAborted();
    render();
  };
  function render(): void {
    list.replaceChildren();
    dialog.querySelector<HTMLElement>(".package-install")!.hidden = !drafts.some(draft => installedLibrary(draft.source.root));
    if (!drafts.length) list.append(element("p", "No extensions selected. Add a folder, URL or ZIP from the project selector."));
    for (const draft of drafts) {
      const { source } = draft;
      const library = installedLibrary(source.root);
      const section = document.createElement("section");
      section.className = "package-source";
      section.dataset.sourceKind = source.automatic ? "game" : library ? "library" : source.root.kind === "local" ? "folder" : "url";
      const heading = document.createElement("div");
      heading.className = "package-source-heading";
      const name = source.label ?? (source.automatic ? "Game extensions" : library ? "Installed extensions" : source.root.kind === "local" ? "Local folder" : "URL source");
      heading.append(element("h3", name));
      if (!source.automatic) {
        const remove = element("button", "Remove source");
        remove.type = "button";
        remove.className = "package-source-remove";
        remove.setAttribute("aria-label", `Remove source ${name}`);
        remove.onclick = () => { drafts.splice(drafts.indexOf(draft), 1); error(""); render(); };
        heading.append(remove);
      }
      section.append(heading);
      if (draft.error) {
        const message = element("p", draft.error);
        message.className = "problem";
        section.append(message);
      } else if (!draft.packages.length && !damagedExtensions(source.root).length) {
        section.append(element("p", library ? "No extensions installed. Choose a ZIP file above." : "No extension packages found."));
      }
      const sorted = draft.packages.map(pkg => ({ draft, pkg })).sort(compare);
      for (const { pkg } of sorted) {
        const { manifest, packagePath } = pkg;
        const row = document.createElement("div");
        row.className = "package-row";
        row.dataset.extensionId = manifest.id;
        const label = document.createElement("label");
        const checkbox = document.createElement("input");
        checkbox.type = "checkbox";
        checkbox.checked = enabled(draft, pkg);
        const title = document.createElement("span");
        title.append(element("strong", manifest.name + (manifest.version ? ` · v${manifest.version}` : "")));
        if (manifest.description) title.append(element("span", manifest.description));
        title.append(element("small", packageDetails(manifest)));
        label.append(checkbox, title);
        const order = element("label", "Priority");
        const priority = document.createElement("input");
        priority.type = "number";
        priority.min = "-2147483648";
        priority.max = "2147483647";
        priority.required = true;
        priority.value = String(priorityOf(draft, pkg));
        priority.setAttribute("aria-label", `Priority for ${manifest.name}`);
        order.append(priority);
        const change = () => {
          error("");
          draft.overrides.set(packagePath, { id: manifest.id, enabled: checkbox.checked, priority: priority.valueAsNumber });
          refresh();
        };
        checkbox.onchange = change;
        priority.oninput = change;
        row.append(label, order);
        if (library) {
          const remove = element("button", "Uninstall");
          remove.type = "button";
          remove.setAttribute("aria-label", `Uninstall ${manifest.name}`);
          remove.onclick = () => {
            if (!confirm(`Remove ${manifest.name} from the installed library? Saved games will be kept.`)) return;
            void run(async () => {
              await removeInstalledExtension(manifest.id);
              draft.overrides.delete(packagePath);
              await reloadLibrary(draft);
            });
          };
          row.append(remove);
        }
        section.append(row);
      }
      for (const damaged of damagedExtensions(source.root)) {
        const row = document.createElement("div");
        row.className = "package-row";
        const title = element("span", `${damaged.id ?? damaged.key} · ${damaged.error}`);
        title.className = "problem";
        const remove = element("button", "Uninstall");
        remove.type = "button";
        remove.setAttribute("aria-label", `Uninstall damaged extension ${damaged.id ?? damaged.key}`);
        remove.onclick = () => {
          if (!confirm("Remove this damaged extension? Saved games will be kept.")) return;
          void run(async () => {
            await removeDamagedExtension(damaged);
            for (const path of draft.overrides.keys()) {
              if (await damagedExtensionFor(source.root, path) === damaged) draft.overrides.delete(path);
            }
            await reloadLibrary(draft);
          });
        };
        row.append(title, remove);
        section.append(row);
      }
      list.append(section);
    }
    refresh();
  }
  dialog.querySelector("h2")!.textContent = initialError ? "Resolve extensions" : "Edit extensions";
  list.inert = false;
  render();
  error(initialError);
  reset.addEventListener("click", () => { drafts.forEach(draft => draft.overrides.clear()); error(""); render(); }, options);
  file.addEventListener("change", () => {
    const zip = file.files?.[0];
    file.value = "";
    if (!zip) return;
    void run(async () => {
      const library = drafts.find(draft => installedLibrary(draft.source.root));
      if (!library) throw new Error("Installed extension library is unavailable");
      notice.textContent = "Installing…";
      const manifest = await installExtensionZip(zip);
      await reloadLibrary(library);
      notice.textContent = `Installed ${manifest.name}. Enable it and apply to use it.`;
    });
  }, options);
  cancel.addEventListener("click", () => dialog.close(), options);
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); }, options);
  dialog.querySelector("form")!.addEventListener("submit", event => {
    event.preventDefault();
    void run(async () => {
      const failure = drafts.find(draft => draft.error);
      if (failure) throw new Error(`Unable to read ${failure.source.label ?? "extension source"}. Remove it or restore access before applying.`);
      for (const draft of drafts) {
        for (const [path, override] of draft.overrides) {
          if (override.enabled && await damagedExtensionFor(draft.source.root, path)) {
            throw new Error(`Enabled extension ${path} is damaged. Uninstall it before applying.`);
          }
        }
      }
      const result = drafts.map(draft => {
        const overrides: Overrides = new Map();
        for (const pkg of draft.packages) {
          const { manifest, packagePath } = pkg;
          const active = enabled(draft, pkg);
          const priority = priorityOf(draft, pkg);
          if (installedLibrary(draft.source.root) || active !== manifest.enabled || priority !== manifest.priority) {
            overrides.set(packagePath, { id: manifest.id, enabled: active, priority });
          }
        }
        return { ...draft.source, overrides, frozen: false };
      });
      const sources = result.filter(source => !installedLibrary(source.root) || source.overrides.size);
      const manifests = await discoverEnabledManifests([...context, ...sources], options);
      options.signal.throwIfAborted();
      validateExtensionSet(manifests);
      validate(manifests);
      const preferences = await Promise.all(result.map(async source =>
        [await preferencesKey(source.root), [...source.overrides]] as const));
      options.signal.throwIfAborted();
      await writeExtensionPreferences(preferences, options.signal);
      options.signal.throwIfAborted();
      selected = { sources, manifests: context.length ? manifests.filter(manifest => !("automatic" in manifest)) : manifests };
      dialog.close();
    });
  }, options);
  const abort = () => dialog.close();
  signal.addEventListener("abort", abort, { once: true });
  const panel = document.querySelector<HTMLElement>("#extension-panel")!;
  const overview = document.querySelector<HTMLElement>("#extension-overview")!;
  const previous = document.activeElement;
  try {
    if (initialError) {
      dialog.showModal();
    } else {
      panel.append(dialog);
      overview.hidden = true;
      dialog.show();
      const row = Array.from(list.querySelectorAll<HTMLElement>(".package-row"))
        .find(item => item.dataset.extensionId === focusId);
      row?.querySelector<HTMLInputElement>("input")?.focus();
      row?.scrollIntoView({ block: "nearest" });
    }
    await new Promise<void>(resolve => dialog.addEventListener("close", () => { events.abort(); resolve(); }, { once: true }));
    signal.throwIfAborted();
    return selected;
  } finally {
    events.abort();
    signal.removeEventListener("abort", abort);
    list.replaceChildren();
    if (!initialError) {
      document.body.append(dialog);
      overview.hidden = false;
      if (!signal.aborted && previous instanceof HTMLElement) previous.focus({ preventScroll: true });
    }
  }
}
