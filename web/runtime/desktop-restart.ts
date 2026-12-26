import { normalizeSources, normalizeUnknownSource, type LaunchSource, type RememberedSource } from "./recent-selection-store.js";

type Project = (Extract<RememberedSource, { kind: "desktop" | "url" }> | { kind: "player" }) & { packages?: never };
type Extension = Extract<LaunchSource, { kind: "desktop" | "url" | "library" }>;
type Package = Pick<NonNullable<LaunchSource["packages"]>[number], "path" | "id" | "priority">;
type RestartExtension = Omit<Extension, "packages"> & { packages?: readonly Package[] };

export interface RestartSelection {
  project: Project;
  extensions: readonly Extension[];
  automaticPackages?: LaunchSource["packages"];
}

type RestartContext = { project: Project; automaticPackages?: readonly Package[]; restarted: true } & (
  | { extension: RestartExtension; extensions?: never }
  | { extension: null; extensions?: readonly RestartExtension[] }
);

function compactPackages(packages: NonNullable<LaunchSource["packages"]>): readonly Package[] {
  return packages.map(({ path, id, priority }) => ({ path, id, priority }));
}

function restorePackages(value: unknown, allowRoot: boolean): NonNullable<LaunchSource["packages"]> | null {
  if (!Array.isArray(value)) return null;
  const packages: NonNullable<LaunchSource["packages"]>[number][] = [];
  for (const pkg of value) {
    if (!pkg || typeof pkg.path !== "string" || (!allowRoot && !pkg.path) ||
      typeof pkg.id !== "string" || !pkg.id || !Number.isInteger(pkg.priority)) return null;
    packages.push({ path: pkg.path, id: pkg.id, name: pkg.id, priority: pkg.priority });
  }
  return packages;
}

function isProject(source: RememberedSource | { kind: "player" } | null | undefined): source is Project {
  return source?.kind === "url" || source?.kind === "desktop" || source?.kind === "player";
}

function isExtension(source: LaunchSource): source is Extension {
  return source.kind === "url" || source.kind === "desktop" || source.kind === "library";
}

export function encodeRestartContext(
  project: RememberedSource | { kind: "player" } | undefined,
  extensions: readonly LaunchSource[] | null,
  automaticPackages: LaunchSource["packages"],
): RestartContext {
  if (!isProject(project) || !extensions?.every(isExtension)) {
    throw new Error("This project cannot be reopened after an app restart");
  }
  const compact = extensions.map(({ packages, ...source }) => ({ ...source, ...(packages !== undefined && { packages: compactPackages(packages) }) }));
  const automatic = automaticPackages === undefined ? {} : { automaticPackages: compactPackages(automaticPackages) };
  return compact.length > 1
    ? { project, extension: null, extensions: compact, ...automatic, restarted: true }
    : { project, extension: compact[0] ?? null, ...automatic, restarted: true };
}

export function decodeRestartContext(value: object, player: boolean): RestartSelection | null {
  const raw = value as Partial<RestartContext>;
  if (raw.restarted !== true || raw.project?.packages !== undefined) return null;
  const project = player && raw.project?.kind === "player" ? { kind: "player" as const } : normalizeUnknownSource(raw.project);
  if (!isProject(project)) return null;
  const entries = raw.extension === null ? raw.extensions ?? [] : raw.extensions === undefined ? [raw.extension] : null;
  const restored = Array.isArray(entries) ? entries.map(entry => {
    if (!entry || entry.packages === undefined) return entry;
    const packages = restorePackages(entry.packages, true);
    return packages && { ...entry, packages };
  }) : null;
  const extensions = restored ? normalizeSources(restored) : null;
  if (!extensions?.every(isExtension)) return null;
  const automaticPackages = raw.automaticPackages === undefined ? undefined : restorePackages(raw.automaticPackages, false);
  if (automaticPackages === null) return null;
  return { project, extensions, ...(automaticPackages !== undefined && { automaticPackages }) };
}
