import { fileReadLimit, isQuickSavePath } from "./provider-http.js";
import { openZip, writeZip } from "./extension-zip.js";
import type { ProjectFileStore } from "./project-file.js";
import { foldPath, normalizePath } from "./provider-paths.js";

const ROOT_SAVE = /^(?:save[0-9]+\.sav|global\.sav|txt[0-9]+\.txt)$/i;
const DATA_SAVE = /^(?:chara|var)_[^/]+\.dat$/i;
const MAX_FILES = 20_000;
const MAX_BYTES = 512 * 1024 * 1024;

function isSave(path: string): boolean {
  return ROOT_SAVE.test(path) || (/^dat\//i.test(path) && DATA_SAVE.test(path.slice(4))) ||
    (/^sav\//i.test(path) && !isQuickSavePath(path));
}

function savePath(path: string): string {
  if (path.startsWith("/") || path.includes("\\") || /^[a-z]:/i.test(path)) throw new Error(`Invalid save path: ${path}`);
  const normalized = normalizePath(path);
  if (!isSave(normalized)) throw new Error(`Invalid save path: ${path}`);
  return normalized;
}

export async function listSaves(store: ProjectFileStore, signal?: AbortSignal): Promise<string[]> {
  const paths: string[] = [];
  for (const directory of ["", "dat", "sav"]) {
    const listing = await store.listFiles(directory, directory === "sav", undefined, signal);
    for (const path of listing.paths) {
      if (isSave(path)) paths.push(path);
      if (paths.length > MAX_FILES) throw new Error("Too many save files");
    }
  }
  return paths;
}

export async function exportSave(store: ProjectFileStore, path: string, signal?: AbortSignal): Promise<Uint8Array> {
  const data = await store.readFile(savePath(path), signal);
  if (data === null) throw new Error(`Save disappeared during export: ${path}`);
  return data;
}

export async function exportSaves(store: ProjectFileStore, signal?: AbortSignal): Promise<Blob> {
  const paths = await listSaves(store, signal);
  const files: { path: string; data: Uint8Array }[] = [];
  let bytes = 0;
  for (const path of paths) {
    signal?.throwIfAborted();
    const data = await exportSave(store, path, signal);
    bytes += data.byteLength;
    if (bytes > MAX_BYTES) throw new Error("Save export exceeds 512 MiB");
    files.push({ path, data });
  }
  if (!files.length) throw new Error("No save files found");
  const archive = writeZip(files);
  if (archive.size > MAX_BYTES) throw new Error("Save export exceeds 512 MiB");
  return archive;
}

export async function importSaves(
  store: ProjectFileStore,
  file: File,
  options: { useSaveFolder: boolean; signal?: AbortSignal; confirmOverwrite?: (paths: readonly string[]) => Promise<boolean> },
): Promise<string[]> {
  const { signal, confirmOverwrite } = options;
  const zip = /\.zip$/i.test(file.name);
  const entries = zip
    ? await openZip(file, { ...(signal && { signal }), maxBytes: MAX_BYTES, maxExpanded: MAX_BYTES, maxEntries: MAX_FILES, maxFileBytes: MAX_BYTES })
    : [{ path: file.name, size: file.size, read: () => file.arrayBuffer().then(data => new Uint8Array(data)) }];
  if (!entries.length) throw new Error("No save files found");
  const files: { path: string; data: Uint8Array; previous: Uint8Array | null }[] = [];
  const conflicts: string[] = [];
  const seen = new Set<string>();
  let total = 0;
  for (const entry of entries) {
    signal?.throwIfAborted();
    const name = entry.path;
    const root = ROOT_SAVE.test(name) && (zip || !options.useSaveFolder);
    const path = savePath(name.includes("/") || root ? name : (DATA_SAVE.test(name) ? "dat/" : "sav/") + name);
    const key = foldPath(path);
    if (seen.has(key)) throw new Error(`Duplicate save path: ${path}`);
    seen.add(key);
    if (entry.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
    const data = await entry.read(signal);
    total += data.byteLength;
    if (total > MAX_BYTES) throw new Error("Save import exceeds 512 MiB");
    const previous = await store.readFileForWrite(path, signal);
    if (previous !== null || await store.readFile(path, signal) !== null) conflicts.push(path);
    files.push({ path, data, previous });
  }
  if (conflicts.length && (!confirmOverwrite || !await confirmOverwrite(conflicts))) throw new Error("Save import cancelled");
  const done: string[] = [];
  try {
    for (const { path, data, previous } of files) {
      if (!await store.writeFileIfCurrent(path, data, previous, signal)) throw new Error(`Save changed during import: ${path}`);
      done.push(path);
    }
  } catch (cause) {
    throw new Error(`Save import stopped after ${done.length} of ${files.length} files. Imported files remain in place. ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
  }
  return done;
}
