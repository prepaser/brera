import type { ProgramSource } from "./protocol.js";
import { foldPath as foldFilePath } from "./provider-paths.js";

export interface SourceIdentityIndex {
  readonly identities: readonly string[];
  readonly indexByIdentity: ReadonlyMap<string, number>;
}

interface IdentityGroupEntry {
  readonly identity: string;
  readonly path: string;
}

export function applySourceEdits(
  sources: readonly ProgramSource[],
  edits: ReadonlyMap<string, string>,
  excluded: string,
  previousSources?: readonly ProgramSource[],
): void {
  if (!edits.size) return;
  const { identities } = indexSourceIdentities(sources);
  const remapped = remapSourceIdentityMap(previousSources, sources, edits.keys());
  const reverse = new Map([...remapped].map(([old, next]) => [next, old] as const));
  for (const [index, source] of sources.entries()) {
    const key = identities[index] ?? "";
    const oldKey = reverse.get(key);
    const text = key === excluded ? undefined : edits.get(key) ?? (oldKey ? edits.get(oldKey) : undefined);
    if (text !== undefined) source.text = text;
  }
}

export function remapSourceIdentityMap(
  previousSources: readonly ProgramSource[] | undefined,
  nextSources: readonly ProgramSource[],
  identities: Iterable<string>,
): ReadonlyMap<string, string> {
  const nextIndex = indexSourceIdentities(nextSources);
  const requested = [...identities];
  const result = new Map<string, string>();
  const previousIndex = previousSources ? indexSourceIdentities(previousSources) : undefined;
  const nextGroups = groupedIdentities(nextSources, nextIndex);
  const previousGroups = previousSources && previousIndex
    ? groupedIdentities(previousSources, previousIndex)
    : undefined;
  for (const identity of requested) {
    if (nextIndex.indexByIdentity.has(identity)) {
      result.set(identity, identity);
      continue;
    }
    const parts = parseIdentity(identity);
    if (!parts) continue;
    const groupKey = `${foldPath(parts.path)}\u0000${parts.layer}`;
    const nextGroup = nextGroups.get(groupKey) ?? [];
    if (!nextGroup.length) continue;
    if (!previousGroups) {
      if (nextGroup.length === 1) result.set(identity, nextGroup[0]!.identity);
      continue;
    }
    const previousGroup = previousGroups.get(groupKey) ?? [];
    if (previousGroup.length !== nextGroup.length) continue;
    const distinctPrevious = new Set(previousGroup.map(({ path }) => sourcePathKey(path)));
    const distinctNext = new Set(nextGroup.map(({ path }) => sourcePathKey(path)));
    if (distinctPrevious.size !== 1 || distinctNext.size !== 1) continue;
    const occurrence = parts.occurrence - 1;
    const previousEntry = previousGroup[occurrence];
    const nextEntry = nextGroup[occurrence];
    if (previousEntry?.identity === identity && nextEntry) result.set(identity, nextEntry.identity);
  }
  return result;
}

function groupedIdentities(
  sources: readonly ProgramSource[],
  index: SourceIdentityIndex,
): Map<string, IdentityGroupEntry[]> {
  const groups = new Map<string, IdentityGroupEntry[]>();
  for (const [position, source] of sources.entries()) {
    const identity = index.identities[position];
    if (!identity) continue;
    const key = `${foldPath(source.path)}\u0000${source.layer}`;
    const group = groups.get(key);
    const entry = { identity, path: source.path };
    if (group) group.push(entry);
    else groups.set(key, [entry]);
  }
  return groups;
}

function parseIdentity(identity: string): {
  readonly path: string;
  readonly layer: string;
  readonly occurrence: number;
} | null {
  const occurrenceSeparator = identity.lastIndexOf("\u0000");
  if (occurrenceSeparator < 0) return null;
  const occurrence = Number(identity.slice(occurrenceSeparator + 1));
  const key = identity.slice(0, occurrenceSeparator);
  const layerSeparator = key.lastIndexOf("\u0000");
  if (layerSeparator < 0 || !Number.isSafeInteger(occurrence) || occurrence < 1) return null;
  return {
    path: key.slice(0, layerSeparator),
    layer: key.slice(layerSeparator + 1),
    occurrence,
  };
}

function sourcePathKey(path: string): string {
  return path.replaceAll("\\", "/");
}

function foldPath(path: string): string {
  return foldFilePath(sourcePathKey(path));
}

export function sourceIdentityKey(source: Pick<ProgramSource, "path" | "layer">): string {
  return `${source.path}\u0000${source.layer}`;
}

export function indexSourceIdentities(
  sources: readonly ProgramSource[],
): SourceIdentityIndex {
  const occurrences = new Map<string, number>();
  const identities: string[] = [];
  const indexByIdentity = new Map<string, number>();
  for (const [index, source] of sources.entries()) {
    const key = sourceIdentityKey(source);
    const occurrence = (occurrences.get(key) ?? 0) + 1;
    occurrences.set(key, occurrence);
    const identity = `${key}\u0000${occurrence}`;
    identities.push(identity);
    indexByIdentity.set(identity, index);
  }
  return { identities, indexByIdentity };
}

export function sourceIndexByIdentity(
  index: SourceIdentityIndex,
  identity: string,
): number {
  return identity ? index.indexByIdentity.get(identity) ?? -1 : -1;
}
