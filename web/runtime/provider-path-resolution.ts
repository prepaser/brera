import type { ProviderEntry } from "./provider-types.js";
import { caseFoldPath, foldPath } from "./provider-paths.js";

export function caseInsensitiveEntryCandidates(
  entries: readonly ProviderEntry[],
  name: string,
): ProviderEntry[] {
  return entryCandidates(entries, name, caseFoldPath);
}

function entryCandidates(
  entries: readonly ProviderEntry[],
  name: string,
  key: (value: string) => string,
): ProviderEntry[] {
  const expected = key(name);
  return entries.filter(
    (entry) => key(entry.path.slice(entry.path.lastIndexOf("/") + 1)) === expected,
  );
}

export function selectCaseInsensitiveEntry(
  entries: readonly ProviderEntry[],
  name: string,
  path = name,
): ProviderEntry | null {
  return selectEntry(caseInsensitiveEntryCandidates(entries, name), name, path);
}

export function selectOverlayIdentityEntry(
  entries: readonly ProviderEntry[],
  name: string,
  path = name,
): ProviderEntry | null {
  return selectEntry(entryCandidates(entries, name, foldPath), name, path);
}

function selectEntry(candidates: readonly ProviderEntry[], name: string, path: string): ProviderEntry | null {
  const exact = candidates.filter((entry) =>
    entry.path.slice(entry.path.lastIndexOf("/") + 1) === name,
  );
  if (exact.length > 1 || (!exact.length && candidates.length > 1)) {
    throw new Error(`${path} has ambiguous case-insensitive matches`);
  }
  return exact[0] ?? candidates[0] ?? null;
}

export function orderedCaseInsensitiveEntries(
  entries: readonly ProviderEntry[],
  name: string,
  path = name,
): ProviderEntry[] {
  const candidates = caseInsensitiveEntryCandidates(entries, name);
  const exact = candidates.filter((entry) =>
    entry.path.slice(entry.path.lastIndexOf("/") + 1) === name,
  );
  if (exact.length > 1 || (!exact.length && candidates.length > 1)) {
    throw new Error(`${path} has ambiguous case-insensitive matches`);
  }
  return exact.length
    ? [...exact, ...candidates.filter((entry) => entry !== exact[0] &&
      foldPath(entry.path.slice(entry.path.lastIndexOf("/") + 1)) === foldPath(name))
      .sort((left, right) => left.path.localeCompare(right.path))]
    : candidates;
}
