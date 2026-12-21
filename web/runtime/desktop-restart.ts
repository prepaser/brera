import { normalizeSources, normalizeUnknownSource, type LaunchSource, type RememberedSource } from "./recent-selection-store.js";

type Project = (Extract<RememberedSource, { kind: "desktop" | "url" }> | { kind: "player" }) & { packages?: never };
type Extension = Extract<LaunchSource, { kind: "desktop" | "url" | "library" }>;

export interface RestartSelection {
  project: Project;
  extensions: readonly Extension[];
  automaticPackages?: LaunchSource["packages"];
}

type RestartContext = Pick<RestartSelection, "project" | "automaticPackages"> & { restarted: true } & (
  | { extension: Extension; extensions?: never }
  | { extension: null; extensions?: readonly Extension[] }
);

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
  return extensions.length > 1
    ? { project, extension: null, extensions, automaticPackages, restarted: true }
    : { project, extension: extensions[0] ?? null, automaticPackages, restarted: true };
}

export function decodeRestartContext(value: object, player: boolean): RestartSelection | null {
  const raw = value as Partial<RestartContext>;
  if (raw.restarted !== true || raw.project?.packages !== undefined) return null;
  const project = player && raw.project?.kind === "player" ? { kind: "player" as const } : normalizeUnknownSource(raw.project);
  if (!isProject(project)) return null;
  const entries = raw.extension === null ? raw.extensions ?? [] : raw.extensions === undefined ? [raw.extension] : null;
  const extensions = Array.isArray(entries) ? normalizeSources(entries) : null;
  if (!extensions?.every(isExtension)) return null;
  const { automaticPackages } = raw;
  if (automaticPackages !== undefined && (!Array.isArray(automaticPackages) || !automaticPackages.every(pkg =>
    pkg && typeof pkg.path === "string" && pkg.path.length > 0 && typeof pkg.id === "string" && pkg.id.length > 0 &&
    typeof pkg.name === "string" && pkg.name.length > 0 && Number.isInteger(pkg.priority)))) return null;
  return { project, extensions, automaticPackages };
}
