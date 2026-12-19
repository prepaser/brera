import { decode } from "@msgpack/msgpack";
import {
  foldPath,
  normalizePath,
} from "./provider-paths.js";
import type { ProviderFile } from "./provider-types.js";
import { RUNTIME_CONFIG_LAYERS } from "./runtime-config.generated.js";

export const MAX_PROJECT_ARTIFACT_BYTES = 64 * 1024 * 1024;
const MAX_PROJECT_ARTIFACT_ENTRIES = 100_000;
export const PROJECT_TEXT_EXTENSIONS = new Set(["erb", "erh"]);
export const PROJECT_DATA_EXTENSIONS = new Set(["csv", "als", "erd"]);

export function normalizeScanPath(path: string): string {
  return path.replaceAll("\\", "/").replace(/^\.\/+/, "").replace(/\/{2,}/g, "/");
}

export function isRuntimeConfigFile(path: string): boolean {
  const normalized = normalizeScanPath(path).toLowerCase();
  return RUNTIME_CONFIG_LAYERS.some(({ path: canonical, fallbackPath }) =>
    normalized === canonical.toLowerCase() || normalized === fallbackPath?.toLowerCase()
  );
}

export function isProjectFile(path: string): boolean {
  const extension = projectExtension(path);
  return isRuntimeConfigFile(path) || PROJECT_DATA_EXTENSIONS.has(extension) || PROJECT_TEXT_EXTENSIONS.has(extension);
}

export function projectExtension(path: string): string {
  const name = normalizeScanPath(path).split("/").at(-1) ?? path;
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

export class ProjectArtifactTooLargeError extends Error {
  constructor(name: string) {
    super(`${name} exceeds byte limit`);
    this.name = "ProjectArtifactTooLargeError";
  }
}

function isProjectIndex(value: unknown): value is { version: 1; files: string[] } {
  return (
    typeof value === "object" &&
    value !== null &&
    "version" in value &&
    value.version === 1 &&
    "files" in value &&
    Array.isArray(value.files) &&
    value.files.length <= MAX_PROJECT_ARTIFACT_ENTRIES &&
    value.files.every((path) => typeof path === "string" && path.length > 0)
  );
}

function isProjectPack(value: unknown): value is { version: 1; files: ProviderFile[] } {
  return (
    typeof value === "object" &&
    value !== null &&
    "version" in value &&
    value.version === 1 &&
    "files" in value &&
    Array.isArray(value.files) &&
    value.files.length <= MAX_PROJECT_ARTIFACT_ENTRIES &&
    value.files.every(
      (file) =>
        typeof file === "object" &&
        file !== null &&
        "path" in file &&
        typeof file.path === "string" &&
        file.path.length > 0 &&
        "data" in file &&
        file.data instanceof Uint8Array,
    )
  );
}

function isRawProjectPack(value: unknown): value is { version: 1; files: { path: Uint8Array }[] } {
  return typeof value === "object" && value !== null && "version" in value && value.version === 1 &&
    "files" in value && Array.isArray(value.files) && value.files.every((file) =>
      typeof file === "object" && file !== null && "path" in file && file.path instanceof Uint8Array
    );
}

export function parseProjectIndex(data: Uint8Array): string[] {
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(data));
  } catch {
    throw new Error("invalid .brera-project.json");
  }
  if (!isProjectIndex(value) || value.files.length > MAX_PROJECT_ARTIFACT_ENTRIES) {
    throw new Error("invalid .brera-project.json");
  }
  const paths = value.files.map((path) => artifactPath(path));
  if (new Set(paths).size !== paths.length) throw new Error("duplicate project artifact path");
  return paths;
}

export function parseProjectPack(data: Uint8Array): ProviderFile[] {
  let value: unknown;
  let raw: unknown;
  try {
    value = decode(data);
    raw = decode(data, { rawStrings: true });
  } catch {
    throw new Error("invalid .brera-project.msgpack");
  }
  if (!isProjectPack(value) || !isRawProjectPack(raw) || value.files.length !== raw.files.length) {
    throw new Error("invalid .brera-project.msgpack");
  }
  let size = 0;
  const files = new Map<string, ProviderFile>();
  const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
  for (const [index, file] of value.files.entries()) {
    const encodedPath = raw.files[index]!.path;
    let decodedPath: string;
    try {
      decodedPath = utf8.decode(encodedPath);
    } catch {
      throw new Error("invalid .brera-project.msgpack");
    }
    size += file.data.byteLength;
    if (size > MAX_PROJECT_ARTIFACT_BYTES) throw new ProjectArtifactTooLargeError(".brera-project.msgpack");
    const path = artifactPath(decodedPath);
    if (files.has(path)) throw new Error("duplicate project artifact path");
    files.set(path, { path, data: file.data });
  }
  return [...files.values()];
}

function artifactPath(path: string): string {
  if (path.includes("\\")) {
    throw new Error(`invalid project artifact path ${path}: backslashes are not supported; regenerate the project index and pack`);
  }
  const normalized = normalizePath(path);
  if (path !== normalized) throw new Error(`invalid project artifact path ${path}: expected a normalized project-relative path`);
  return path;
}

export function filterScopedProjectPaths(paths: readonly string[], prefix: string): string[] {
  const scoped = scopeProjectPaths(paths, prefix);
  return [...new Set(scoped.map(({ relative }) => relative))];
}

export function filterScopedProjectFiles(files: readonly ProviderFile[], prefix: string): ProviderFile[] {
  const result = new Map<string, ProviderFile>();
  for (const { relative, data } of scopeProjectFiles(files, prefix)) {
    result.set(relative, { path: relative, data });
  }
  return [...result.values()];
}

interface ScopedProjectPath {
  readonly path: string;
  readonly relative: string;
}

function scopeProjectPaths(paths: readonly string[], prefix: string): ScopedProjectPath[] {
  const normalizedPaths = paths.map((path) => normalizePath(path));
  const normalizedPrefix = normalizePath(prefix);
  const exactMarker = `${normalizedPrefix}/`;
  const exact = normalizedPaths.filter((path) => path.startsWith(exactMarker));
  if (exact.length) {
    return exact.map((path) => ({ path, relative: path.slice(exactMarker.length) }));
  }

  const foldedMarker = foldPath(exactMarker);
  const matches = normalizedPaths.filter((path) => foldPath(path).startsWith(foldedMarker));
  if (!matches.length) return [];
  const prefixDepth = normalizedPrefix.split("/").length;
  const actualPrefixes = new Set(
    matches.map((path) => path.split("/").slice(0, prefixDepth).join("/")),
  );
  if (actualPrefixes.size > 1) {
    throw new Error(`${normalizedPrefix} has ambiguous case-insensitive project scope`);
  }
  const actualPrefix = actualPrefixes.values().next().value as string;
  const marker = `${actualPrefix}/`;
  return matches.map((path) => ({ path, relative: path.slice(marker.length) }));
}

function scopeProjectFiles(
  files: readonly ProviderFile[],
  prefix: string,
): Array<ScopedProjectPath & { readonly data: Uint8Array }> {
  const byPath = new Map(files.map((file) => {
    const path = normalizePath(file.path);
    return [path, file] as const;
  }));
  return scopeProjectPaths([...byPath.keys()], prefix).map(({ path, relative }) => ({
    path,
    relative,
    data: byPath.get(path)!.data,
  }));
}
