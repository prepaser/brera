import { fileReadLimit, isGameSave, ROOT_SAVE, DATA_SAVE } from "./provider-policy.js";
import { openZip, writeZipStream, ZipReadBatch, type ZipEntry } from "./extension-zip.js";
import { MAX_RETAINED_PREVIOUS, PartialFileWriteError, type DirectoryIndex, type PreparedFileWrite, type ProjectFileStore } from "./project-file.js";
import { foldPath, hasOverlayAncestor, normalizePath } from "./provider-paths.js";

const MAX_FILES = 20_000;
const MAX_BYTES = 512 * 1024 * 1024;

function savePath(path: string): string {
  if (path.startsWith("/") || path.includes("\\") || /^[a-z]:/i.test(path)) throw new Error(`Invalid save path: ${path}`);
  const normalized = normalizePath(path);
  if (!isGameSave(normalized)) throw new Error(`Invalid save path: ${path}`);
  return normalized;
}

export async function listSaves(store: ProjectFileStore, signal?: AbortSignal): Promise<string[]> {
  const paths: string[] = [];
  for (const directory of ["", "dat", "sav"]) {
    const listing = await store.listFiles(directory, directory === "sav", undefined, signal);
    for (const path of listing.paths) {
      if (isGameSave(path)) paths.push(path);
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
  if (!paths.length) throw new Error("No save files found");
  return writeZipStream(paths, path => exportSave(store, path, signal), { ...(signal && { signal }), maxBytes: MAX_BYTES });
}

export async function importSaves(
  store: ProjectFileStore,
  file: File,
  options: { useSaveFolder: boolean; signal?: AbortSignal; confirmOverwrite?: (paths: readonly string[]) => Promise<boolean> },
): Promise<string[]> {
  const { signal, confirmOverwrite } = options;
  const zip = /\.zip$/i.test(file.name);
  const archive = zip
    ? await openZip(file, { ...(signal && { signal }), maxBytes: MAX_BYTES, maxExpanded: MAX_BYTES, maxEntries: MAX_FILES, maxFileBytes: MAX_BYTES })
    : undefined;
  const entries: Pick<ZipEntry, "path" | "size" | "read">[] = archive
    ?? [{ path: file.name, size: file.size, read: () => file.arrayBuffer().then(data => new Uint8Array(data)) }];
  const batch = archive && new ZipReadBatch([...archive]);
  if (!entries.length) throw new Error("No save files found");
  const seen = new Set<string>();
  let total = 0;
  const destinations = entries.map(entry => {
    signal?.throwIfAborted();
    const name = entry.path;
    const root = ROOT_SAVE.test(name) && (zip || !options.useSaveFolder);
    const path = savePath(name.includes("/") || root ? name : (DATA_SAVE.test(name) ? "dat/" : "sav/") + name);
    const key = foldPath(path);
    if (seen.has(key)) throw new Error(`Duplicate save path: ${path}`);
    seen.add(key);
    if (entry.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
    total += entry.size;
    if (total > MAX_BYTES) throw new Error("Save import exceeds 512 MiB");
    return { path, entry };
  });
  const files: { path: string; data: Blob; prepared: PreparedFileWrite }[] = [];
  for (const { path } of destinations) {
    if (hasOverlayAncestor(foldPath(path), seen)) throw new Error(`Save file is also a directory: ${path}`);
  }
  const conflicts: string[] = [];
  const directories: DirectoryIndex = new Map();
  const budget = { remaining: MAX_RETAINED_PREVIOUS };
  for (const { path, entry } of destinations) {
    signal?.throwIfAborted();
    const data = new Blob([await entry.read(signal, batch) as Uint8Array<ArrayBuffer>]);
    const prepared = await store.prepareWrite(path, budget, signal, directories);
    if (prepared.primary.data !== null || await store.fileExists(path, signal, directories)) conflicts.push(path);
    files.push({ path, data, prepared });
  }
  signal?.throwIfAborted();
  if (conflicts.length && (!confirmOverwrite || !await confirmOverwrite(conflicts))) throw new Error("Save import cancelled");
  const done: string[] = [];
  try {
    for (const file of files) {
      signal?.throwIfAborted();
      const { path, data, prepared } = file;
      const bytes = new Uint8Array(await data.arrayBuffer());
      if (!await store.writePreparedFile(bytes, prepared, signal)) throw new Error(`Save changed during import: ${path}`);
      done.push(path);
    }
  } catch (cause) {
    const written = done.length + Number(cause instanceof PartialFileWriteError);
    throw new Error(`Save import stopped after ${written} of ${files.length} files. Imported files remain in place. ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
  }
  return done;
}
