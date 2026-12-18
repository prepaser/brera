import type { ProviderEntry } from "./provider-types.js";

export function normalizePath(path: string, allowEmpty = false): string {
  const normalized = path.replaceAll("\\", "/").replace(/^\/+|\/+$/g, "");
  const parts = normalized.split("/").filter(Boolean);
  if (
    (!allowEmpty && !parts.length) ||
    parts.some((part) => part === "." || part === ".." || part.includes("\0"))
  ) {
    throw new Error(`unsafe provider path: ${path}`);
  }
  return parts.join("/");
}

export function overlayPathKey(path: string, allowEmpty = false): string {
  return foldPath(normalizePath(path, allowEmpty));
}

export function foldPath(value: string): string {
  const lower = value.toLowerCase();
  if (!value.includes("\u0130")) return lower;
  let offset = 0;
  const result: string[] = [];
  for (const character of value) {
    const length = character.toLowerCase().length;
    result.push(character === "\u0130" ? character : lower.slice(offset, offset + length));
    offset += length;
  }
  return result.join("");
}

export function caseFoldPath(value: string): string {
  return foldPath(value).replaceAll("\u03c2", "\u03c3");
}

export function hasOverlayAncestor(
  key: string,
  ...collections: readonly (ReadonlyMap<string, unknown> | ReadonlySet<string>)[]
): boolean {
  const entries = collections.reduce((count, collection) => count + collection.size, 0);
  if (!entries) return false;
  let work = 0;
  for (let index = key.indexOf("/"); index >= 0; index = key.indexOf("/", index + 1)) {
    work += index;
    if (work > Math.min(4 * 1024 * 1024, entries * key.length)) {
      for (const collection of collections) {
        for (const candidate of collection.keys()) {
          if (candidate.length < key.length && key[candidate.length] === "/" && key.startsWith(candidate)) return true;
        }
      }
      return false;
    }
  }
  for (let index = key.indexOf("/"); index >= 0; index = key.indexOf("/", index + 1)) {
    const prefix = key.slice(0, index);
    if (collections.some((collection) => collection.has(prefix))) return true;
  }
  return false;
}

export function overlayAncestors(path: string): string[] {
  const normalized = normalizePath(path, true);
  if (!normalized) return [];
  const parts = normalized.split("/");
  return parts.slice(0, -1).map((_, index) => foldPath(parts.slice(0, index + 1).join("/")));
}

export function pathParts(path: string, allowEmpty = false): string[] {
  const normalized = normalizePath(path, allowEmpty);
  return normalized ? normalized.split("/") : [];
}

export function joinPath(parent: string, name: string): string {
  return normalizePath(parent ? `${parent}/${name}` : name);
}

export function resolveRelativePath(parent: string, child: string): string {
  const normalizedParent = normalizePath(parent, true);
  const value = child.replaceAll("\\", "/");
  if (/^(?:\/|[a-z]:\/)/i.test(value) || value.includes("\0")) {
    throw new Error(`unsafe provider path: ${child}`);
  }
  const resolved: string[] = [];
  for (const part of `${normalizedParent}/${value}`.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!resolved.length) throw new Error(`unsafe provider path: ${child}`);
      resolved.pop();
      continue;
    }
    resolved.push(part);
  }
  return normalizePath(resolved.join("/"));
}

export function parentPath(path: string): string {
  return path.split("/").slice(0, -1).join("/");
}

export function normalizedRevisionPaths(paths: readonly string[]): string[] {
  return [...new Set(paths.map((path) => normalizePath(path)))].sort((left, right) =>
    left.localeCompare(right),
  );
}

export async function localParent(
  root: FileSystemDirectoryHandle,
  parts: readonly string[],
  create: boolean,
): Promise<{ directory: FileSystemDirectoryHandle; name: string }> {
  let directory = root;
  for (const part of parts.slice(0, -1)) {
    directory = await directory.getDirectoryHandle(part, { create });
  }
  return { directory, name: parts.at(-1) ?? "" };
}

export function compareEntries(left: ProviderEntry, right: ProviderEntry): number {
  return left.path.localeCompare(right.path);
}

export function deduplicate(entries: ProviderEntry[]): ProviderEntry[] {
  return [...new Map(entries.map((entry) => [`${entry.invalidUtf8 ? "\0" : ""}${entry.path}`, entry])).values()].sort(
    compareEntries,
  );
}

export function deduplicateOverlay(entries: ProviderEntry[]): ProviderEntry[] {
  return [...new Map(entries.map((entry) => [foldPath(entry.path), entry])).values()].sort(
    compareEntries,
  );
}

export function deduplicatePaths(paths: readonly string[]): string[] {
  return [
    ...new Map(paths.map((path) => [foldPath(path), path])).values(),
  ].sort((left, right) => left.localeCompare(right));
}
