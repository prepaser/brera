import { RecentSelectionHistory, type RecentLaunch, type RecentSelectionState, type RememberedSource } from "./recent-selection-store.js";

export function createRecentSelectionUi(actions: {
  project(source: RememberedSource): Promise<void>;
  extension(source: RememberedSource): Promise<void>;
  launch(entry: RecentLaunch): Promise<void>;
}): { history: RecentSelectionHistory; setLoading(value: boolean): void } {
  const projects = document.querySelector<HTMLElement>("#select-recent-projects");
  const extensions = document.querySelector<HTMLElement>("#select-recent-extensions");
  const launches = document.querySelector<HTMLElement>("#select-recent-launches");
  const clearProjects = document.querySelector<HTMLButtonElement>("#clear-selection-history");
  const clearExtensions = document.querySelector<HTMLButtonElement>("#clear-extension-history");
  const clearLaunches = document.querySelector<HTMLButtonElement>("#clear-launch-history");
  const notice = document.querySelector<HTMLElement>("#select-recent");
  let busy = false;
  let loading = false;
  const disabled = () => {
    for (const element of [projects, extensions, launches, clearProjects, clearExtensions, clearLaunches]) {
      if (element instanceof HTMLButtonElement) element.disabled = busy || loading;
      else for (const button of element?.querySelectorAll("button") ?? []) button.disabled = busy || loading;
    }
  };
  const run = async (action: () => Promise<void>) => {
    if (busy || loading) return;
    busy = true;
    disabled();
    try { await action(); }
    catch (error) { if (notice) notice.textContent = error instanceof Error ? error.message : String(error); }
    finally { busy = false; disabled(); }
  };
  const row = (label: string, detail: string, open: () => Promise<void>, remove: () => Promise<void>, summary?: string) => {
    const element = document.createElement("div");
    element.className = "select-history-item";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "select-history-open";
    if (summary === undefined) button.textContent = label;
    else {
      const title = document.createElement("strong");
      title.textContent = label;
      const subtitle = document.createElement("small");
      subtitle.textContent = summary;
      button.append(title, subtitle);
    }
    button.title = detail;
    button.setAttribute("aria-label", `${summary ? "Launch " : ""}${label} — ${detail.replace(/\n/g, "; ")}`);
    button.addEventListener("click", () => { void run(open); });
    const forget = document.createElement("button");
    forget.type = "button";
    forget.className = "select-history-remove";
    forget.textContent = "×";
    forget.setAttribute("aria-label", summary ? `Forget ${label} — ${summary}` : `Forget ${label}`);
    forget.title = "Remove from history";
    forget.addEventListener("click", () => { void run(remove); });
    element.append(button, forget);
    return element;
  };
  const render = (state: RecentSelectionState, warning?: string) => {
    if (projects) {
      projects.replaceChildren(...state.projects.map(entry => row(
        entry.source.name, describe(entry.source),
        () => actions.project(entry.source),
        () => history.forget("projects", entry.id),
      )));
      projects.hidden = state.projects.length === 0;
    }
    if (extensions) {
      extensions.replaceChildren(...state.extensions.map(entry => row(
        entry.source.name, describe(entry.source),
        () => actions.extension(entry.source),
        () => history.forget("extensions", entry.id),
      )));
      extensions.hidden = state.extensions.length === 0;
    }
    if (launches) {
      launches.replaceChildren(...state.launches.map(entry => {
        const names = entry.extensions.flatMap(source => source.packages?.map(pkg => pkg.name) ?? [source.name]);
        const summary = names.join(", ") || "No external extensions";
        const details = [describe(entry.project)];
        for (const source of entry.extensions) {
          details.push(describe(source));
          for (const pkg of source.packages ?? []) details.push(`${pkg.name} (priority ${pkg.priority})`);
        }
        if (!names.length) details.push(summary);
        return row(
          entry.project.name, details.join("\n"),
          () => actions.launch(entry),
          () => history.forget("launches", entry.id),
          summary,
        );
      }));
      launches.hidden = state.launches.length === 0;
    }
    if (clearProjects) clearProjects.hidden = !state.projects.length;
    if (clearExtensions) clearExtensions.hidden = !state.extensions.length;
    if (clearLaunches) clearLaunches.hidden = !state.launches.length;
    if (notice) notice.textContent = warning ?? "";
    disabled();
  };
  const history = new RecentSelectionHistory(render);
  clearProjects?.addEventListener("click", () => { void run(() => history.forget("projects")); });
  clearExtensions?.addEventListener("click", () => { void run(() => history.forget("extensions")); });
  clearLaunches?.addEventListener("click", () => { void run(() => history.forget("launches")); });
  return { history, setLoading(value) { loading = value; disabled(); } };
}

function describe(source: RememberedSource): string {
  if (source.kind === "library") return source.name;
  if (source.kind === "local") return `Local folder · ${source.name}`;
  if (source.kind === "zip") return `ZIP game · ${source.name}`;
  if (source.kind === "desktop") return `Desktop folder · ${source.name} (${shortIdentity(source.identity)})`;
  const url = new URL(source.url);
  return `URL · ${url.origin}${url.pathname} [ref ${opaqueUrlReference(source.url)}]`;
}

function shortIdentity(identity: string): string {
  if (identity.length <= 64) return identity;
  return `${identity.slice(0, 28)}…${identity.slice(-28)}`;
}

function opaqueUrlReference(value: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, "0");
}
