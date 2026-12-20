import { readSettingsStrict, updateSettings } from "./settings-store.js";

const STORAGE_KEY = "recent-selections";
const MAX_ITEMS = 10;
const MAX_ID_LENGTH = 200;
const MAX_NAME_LENGTH = 200;
const MAX_URL_LENGTH = 4096;
const MAX_IDENTITY_LENGTH = 1024;
const CONTROL_CHARACTERS = /[\u0000-\u001f\u007f]/u;

export type RememberedSource =
  | { readonly kind: "library"; readonly name: "Installed extensions" }
  | { readonly kind: "zip"; readonly name: string; readonly id: string }
  | { readonly kind: "local"; readonly name: string; readonly handle: FileSystemDirectoryHandle }
  | { readonly kind: "url"; readonly name: string; readonly url: string }
  | { readonly kind: "desktop"; readonly name: string; readonly identity: string };

export interface RecentEntry {
  readonly id: string;
  readonly source: RememberedSource;
}

type LaunchPackage = { path: string; id: string; name: string; priority: number };
export type LaunchSource = RememberedSource & { readonly packages?: readonly LaunchPackage[] };

export interface RecentLaunch {
  readonly id: string;
  readonly project: RememberedSource;
  readonly extensions: readonly LaunchSource[];
}

export interface RecentSelectionState {
  readonly projects: readonly RecentEntry[];
  readonly extensions: readonly RecentEntry[];
  readonly launches: readonly RecentLaunch[];
}

type SelectionKind = "projects" | "extensions";
type RecentSelectionCallback = (state: RecentSelectionState, warning?: string) => void;

const EMPTY_STATE = freezeState([], [], []);

export class RecentSelectionHistory {
  readonly #onChange: RecentSelectionCallback;
  readonly #ready: Promise<void>;
  #state: RecentSelectionState = EMPTY_STATE;
  #tail: Promise<void> = Promise.resolve();

  constructor(onChange: RecentSelectionCallback) {
    this.#onChange = onChange;
    this.#ready = this.#enqueue(async () => {
      let stored: unknown = null;
      try {
        stored = await readSettingsStrict<unknown>(STORAGE_KEY);
      } catch {
        this.#notify("Unable to restore recent selections.");
        return;
      }
      this.#state = await decodeState(stored);
      this.#notify();
    });
  }

  get ready(): Promise<void> {
    return this.#ready;
  }

  get state(): RecentSelectionState {
    return this.#state;
  }

  rememberProject(project: RememberedSource): Promise<void> {
    return this.rememberLaunch(project, null);
  }

  rememberExtension(source: RememberedSource): Promise<void> {
    return this.#enqueue(async () => {
      const normalized = normalizeSource(source);
      if (!normalized || normalized.kind === "zip") {
        this.#notify("Unable to remember an invalid extension selection.");
        return;
      }
      await this.#mutate(async state => freezeState(state.projects, await rememberEntry(state.extensions, normalized), state.launches));
    });
  }

  rememberLaunch(project: RememberedSource, extensions: readonly LaunchSource[] | null): Promise<void> {
    return this.#enqueue(async () => {
      const normalizedProject = normalizeSource(project);
      const normalizedExtensions = extensions === null ? null : normalizeSources(extensions);
      if (!normalizedProject || normalizedProject.kind === "library" || extensions !== null && !normalizedExtensions) {
        this.#notify("Unable to remember an invalid project selection.");
        return;
      }
      await this.#mutate(async (state) => {
        const projects = await rememberEntry(state.projects, normalizedProject);
        if (!normalizedExtensions) return freezeState(projects, state.extensions, state.launches);
        let match = -1;
        for (let index = 0; index < state.launches.length; index += 1) {
          const entry = state.launches[index];
          if (entry && await sourcesEqual(entry.project, normalizedProject) && await sourceListsEqual(entry.extensions, normalizedExtensions)) {
            match = index;
            break;
          }
        }
        const id = match >= 0 ? state.launches[match]?.id ?? newId() : newId();
        const launches = [
          { id, project: normalizedProject, extensions: normalizedExtensions },
          ...state.launches.filter((_entry, index) => index !== match),
        ].slice(0, MAX_ITEMS);
        return freezeState(projects, state.extensions, launches);
      });
    });
  }

  forget(kind: keyof RecentSelectionState, id?: string): Promise<void> {
    return this.#enqueue(() => this.#mutate(async state => {
      const remaining = id ? state[kind].filter(entry => entry.id !== id) : [];
      return Object.freeze({ ...state, [kind]: Object.freeze(remaining) });
    }));
  }

  forgetZip(id: string): Promise<void> {
    return this.#enqueue(() => this.#mutate(async state => freezeState(
      state.projects.filter(entry => entry.source.kind !== "zip" || entry.source.id !== id),
      state.extensions,
      state.launches.filter(entry => entry.project.kind !== "zip" || entry.project.id !== id),
    )));
  }

  #enqueue(operation: () => Promise<void>): Promise<void> {
    const result = this.#tail.catch(() => undefined).then(operation);
    this.#tail = result.catch(() => undefined);
    return result;
  }

  async #mutate(
    operation: (state: RecentSelectionState) => Promise<RecentSelectionState>,
  ): Promise<void> {
    try {
      const next = await updateSettings<RecentSelectionState>(
        STORAGE_KEY,
        async (latest) => operation(await decodeState(latest)),
      );
      this.#state = next;
      this.#notify();
    } catch {
      this.#notify("Recent selections could not be saved.");
    }
  }

  #notify(warning?: string): void {
    try {
      this.#onChange(this.#state, warning);
    } catch {
      // A view callback must not break selection persistence.
    }
  }
}

function freezeState(
  projects: readonly RecentEntry[],
  extensions: readonly RecentEntry[],
  launches: readonly RecentLaunch[],
): RecentSelectionState {
  return Object.freeze({
    projects: Object.freeze([...projects]),
    extensions: Object.freeze([...extensions]),
    launches: Object.freeze([...launches]),
  });
}

async function rememberEntry(entries: readonly RecentEntry[], source: RememberedSource): Promise<RecentEntry[]> {
  let match = -1;
  for (let index = 0; index < entries.length; index += 1) {
    const entry = entries[index];
    if (entry && await sourcesEqual(entry.source, source)) {
      match = index;
      break;
    }
  }
  const id = match >= 0 ? entries[match]?.id ?? newId() : newId();
  return [{ id, source }, ...entries.filter((_entry, index) => index !== match)].slice(0, MAX_ITEMS);
}

function normalizeSource(source: RememberedSource): RememberedSource | null {
  if (!source || typeof source !== "object") return null;
  const name = boundedText(source.name, MAX_NAME_LENGTH);
  if (!name) return null;
  if (source.kind === "library") return { kind: "library", name: "Installed extensions" };
  if (source.kind === "zip") {
    const id = boundedText(source.id, MAX_ID_LENGTH);
    return id ? { kind: "zip", name, id } : null;
  }
  if (source.kind === "url") {
    const url = normalizeUrl(source.url);
    return url ? { kind: "url", name, url } : null;
  }
  if (source.kind === "desktop") {
    const identity = boundedText(source.identity, MAX_IDENTITY_LENGTH);
    if (!identity || /[\\/]/u.test(identity) || /^[a-z][a-z\d+.-]*:/iu.test(identity) && !identity.startsWith("native-")) {
      return null;
    }
    return { kind: "desktop", name, identity };
  }
  if (source.kind !== "local" || !isDirectoryHandle(source.handle)) return null;
  return { kind: "local", name, handle: source.handle };
}

async function decodeState(value: unknown): Promise<RecentSelectionState> {
  if (!value || typeof value !== "object") return EMPTY_STATE;
  const raw = value as { projects?: unknown; launches?: unknown; extensions?: unknown };
  const storedProjects = Array.isArray(raw.projects) ? raw.projects : raw.launches;
  return freezeState(await decodeEntries(storedProjects, "projects"), await decodeEntries(raw.extensions, "extensions"), await decodeLaunches(raw.launches));
}

async function decodeLaunches(value: unknown): Promise<RecentLaunch[]> {
  const launches: RecentLaunch[] = [];
  const ids = new Set<string>();
  if (!Array.isArray(value)) return launches;
  for (const item of value) {
    if (launches.length === MAX_ITEMS) break;
    if (!item || typeof item !== "object") continue;
    const entry = item as { id?: unknown; project?: unknown; extension?: unknown; extensions?: unknown };
    const id = boundedText(entry.id, MAX_ID_LENGTH);
    const project = normalizeUnknownSource(entry.project);
    const rawExtensions = entry.extensions === undefined ? entry.extension === null ? [] : [entry.extension] : entry.extensions;
    const extensions = Array.isArray(rawExtensions) ? normalizeSources(rawExtensions) : null;
    if (!id || ids.has(id) || !project || project.kind === "library" || !extensions) continue;
    let duplicate = false;
    for (const existing of launches) {
      if (await sourcesEqual(existing.project, project) && await sourceListsEqual(existing.extensions, extensions)) {
        duplicate = true;
        break;
      }
    }
    if (duplicate) continue;
    ids.add(id);
    launches.push({ id, project, extensions });
  }
  return launches;
}

async function decodeEntries(value: unknown, kind: SelectionKind): Promise<RecentEntry[]> {
  const entries: RecentEntry[] = [];
  const ids = new Set<string>();
  if (!Array.isArray(value)) return entries;
  for (const item of value) {
    if (entries.length === MAX_ITEMS) break;
    if (!item || typeof item !== "object") continue;
    const entry = item as { id?: unknown; source?: unknown; project?: unknown };
    const id = boundedText(entry.id, MAX_ID_LENGTH);
    const source = normalizeUnknownSource(kind === "projects" ? entry.source ?? entry.project : entry.source);
    if (!id || ids.has(id) || !source || kind === "projects" && source.kind === "library" || kind === "extensions" && source.kind === "zip") continue;
    let duplicate = false;
    for (const existing of entries) {
      if (await sourcesEqual(existing.source, source)) {
        duplicate = true;
        break;
      }
    }
    if (duplicate) continue;
    ids.add(id);
    entries.push({ id, source });
  }
  return entries;
}

export function normalizeUnknownSource(value: unknown): RememberedSource | null {
  return value && typeof value === "object" ? normalizeSource(value as RememberedSource) : null;
}

function normalizeUrl(value: unknown): string | null {
  if (typeof value !== "string" || value.length > MAX_URL_LENGTH) return null;
  try {
    const url = new URL(value);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (!url.pathname.endsWith("/")) url.pathname += "/";
    return url.href;
  } catch {
    return null;
  }
}

function boundedText(value: unknown, limit: number): string | null {
  if (typeof value !== "string" || value.length === 0 || value.length > limit) return null;
  if (CONTROL_CHARACTERS.test(value)) return null;
  return value.trim() || null;
}

function isDirectoryHandle(value: unknown): value is FileSystemDirectoryHandle {
  if (!value || typeof value !== "object") return false;
  const handle = value as Partial<FileSystemDirectoryHandle>;
  return handle.kind === "directory" &&
    typeof handle.getDirectoryHandle === "function" &&
    typeof handle.getFileHandle === "function" &&
    typeof handle.isSameEntry === "function";
}

export function normalizeSources(values: readonly unknown[]): readonly LaunchSource[] | null {
  const sources: LaunchSource[] = [];
  for (const value of values) {
    const source = normalizeUnknownSource(value);
    if (!source || source.kind === "zip") return null;
    const packages = (value as LaunchSource).packages;
    if (packages === undefined) {
      sources.push(source);
      continue;
    }
    if (!Array.isArray(packages)) return null;
    const selected: LaunchPackage[] = [];
    for (const pkg of packages) {
      if (!pkg || typeof pkg.path !== "string" || typeof pkg.id !== "string" || typeof pkg.name !== "string" || !Number.isInteger(pkg.priority)) return null;
      selected.push({ path: pkg.path, id: pkg.id, name: pkg.name, priority: pkg.priority });
    }
    sources.push({ ...source, packages: selected });
  }
  return sources;
}

function packagesEqual(a: LaunchSource["packages"], b: LaunchSource["packages"]): boolean {
  if (!a || !b) return a === b;
  if (a.length !== b.length) return false;
  const byId = new Map(b.map(pkg => [pkg.id, pkg]));
  return a.every(pkg => {
    const other = byId.get(pkg.id);
    return other?.path === pkg.path && other.priority === pkg.priority;
  });
}

async function sourceListsEqual(left: readonly LaunchSource[], right: readonly LaunchSource[]): Promise<boolean> {
  if (left.length !== right.length) return false;
  const remaining = [...right];
  nextSource: for (const source of left) {
    for (const [index, other] of remaining.entries()) {
      if (!packagesEqual(source.packages, other.packages) || !await sourcesEqual(source, other)) continue;
      remaining.splice(index, 1);
      continue nextSource;
    }
    return false;
  }
  return true;
}

export async function sourcesEqual(left: RememberedSource, right: RememberedSource): Promise<boolean> {
  if (left.kind !== right.kind) return false;
  if (left.kind === "library") return true;
  if (left.kind === "zip" && right.kind === "zip") return left.id === right.id;
  if (left.kind === "url" && right.kind === "url") return left.url === right.url;
  if (left.kind === "desktop" && right.kind === "desktop") return left.identity === right.identity;
  if (left.kind !== "local" || right.kind !== "local") return false;
  if (left.handle === right.handle) return true;
  try {
    return await left.handle.isSameEntry(right.handle);
  } catch {
    return false;
  }
}

function newId(): string {
  const randomUuid = globalThis.crypto?.randomUUID;
  if (randomUuid) return randomUuid.call(globalThis.crypto);
  return `recent-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}
