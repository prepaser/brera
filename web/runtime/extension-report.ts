import type { LoadedExtensionSelection } from "./extension.js";
import { foldPath } from "./provider-paths.js";
import type { ResourceInventory } from "./provider.js";

export interface ExtensionReport {
  patches: {
    id: string;
    type: string;
    pattern: string;
    filename?: string;
    matches: number;
    paths: string[];
    expected?: number;
  }[];
  warnings: string[];
  overlaps?: string[];
}

export function resourceConflicts(
  selection: LoadedExtensionSelection,
  base: ResourceInventory,
  packages: readonly ResourceInventory[],
): string[] {
  const owners = new Map<string, string>();
  const messages: string[] = [];
  const visit = (inventory: ResourceInventory, owner: string) => {
    for (const { path } of inventory.files) {
      const key = foldPath(path);
      const previous = owners.get(key);
      if (previous && owner !== previous) messages.push(`Resource ${path}: ${owner} takes precedence over ${previous}.`);
      owners.set(key, owner);
    }
  };
  let visitedBase = false;
  selection.extensions.forEach(({ manifest }, index) => {
    if (!visitedBase && manifest.priority >= 0) {
      visit(base, "project");
      visitedBase = true;
    }
    visit(packages[index]!, `extension "${manifest.id}"`);
  });
  if (!visitedBase) visit(base, "project");
  return messages;
}

export interface ExtensionSummary {
  packages: string[];
  report: ExtensionReport;
  resources: string[];
}

export function extensionSummary(
  selection: LoadedExtensionSelection, report: ExtensionReport, resources: string[],
): ExtensionSummary {
  const packages = selection.extensions.map(({ manifest }) =>
    `${manifest.name} (${manifest.id}${manifest.version ? ` v${manifest.version}` : ""}) · priority ${manifest.priority}`);
  return { packages, report, resources };
}

export function extensionWarnings(summary: ExtensionSummary): string[] {
  return [...summary.report.warnings, ...summary.resources];
}

export function showExtensionReport(summary: ExtensionSummary, signal?: AbortSignal): Promise<boolean> {
  signal?.throwIfAborted();
  const dialog = document.querySelector<HTMLDialogElement>("#extension-report")!;
  const body = dialog.querySelector<HTMLElement>(".extension-body")!;
  body.replaceChildren();
  const section = (title: string, lines: string[], warning = false) => {
    if (!lines.length) return;
    const heading = document.createElement("h3");
    heading.textContent = title;
    if (warning) heading.classList.add("problem");
    const list = document.createElement("ul");
    for (const text of lines) {
      const item = document.createElement("li");
      item.textContent = text;
      list.append(item);
    }
    body.append(heading, list);
  };
  section(signal ? "Review before playing" : "Warnings", extensionWarnings(summary), true);
  section("Load order", summary.packages);
  section("Patches", summary.report.patches.map(patch => {
    const count = `${patch.matches} ${patch.matches === 1 ? "match" : "matches"}`;
    const expected = patch.expected === undefined ? "" : ` (expected ${patch.expected})`;
    const rule = [patch.filename, patch.pattern].filter(Boolean).join(" · ");
    return `${patch.id} · ${count}${expected} · ${rule}${patch.paths.length ? " → " + patch.paths.join(", ") : ""}`;
  }));
  section("Overlapping patches", summary.report.overlaps ?? []);
  dialog.querySelector<HTMLElement>("#extension-continue")!.hidden = !signal;
  dialog.querySelector<HTMLElement>("#extension-back")!.textContent = signal ? "Back" : "Close";
  dialog.returnValue = "";
  dialog.showModal();
  body.scrollTop = 0;
  return new Promise(resolve => {
    const cancel = () => dialog.close("cancel");
    signal?.addEventListener("abort", cancel, { once: true });
    dialog.addEventListener("close", () => {
      signal?.removeEventListener("abort", cancel);
      resolve(dialog.returnValue === "continue" && !signal?.aborted);
    }, { once: true });
  });
}
