import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { timeBudget } from "./runtime-helpers.js";
import { openZip, type ZipEntry } from "./extension-zip.js";
import { ZipFileProvider, zipDirectory } from "./zip-provider.js";
import { Sha256, digestHex } from "./sha256.js";
import { findGames } from "./game-library.js";

const DATABASE = "brera-game-library";
const STORE = "games";
const MAX_ARCHIVE_BYTES = 1024 * 1024 * 1024;

export interface GameZip {
  readonly id: string;
  readonly name: string;
  readonly digest: string;
  readonly prefix: string;
  readonly external?: FileSystemDirectoryHandle;
  readonly archive: Blob | null;
  readonly removedAt?: number;
}

export interface InspectedGameZip {
  readonly name: string;
  readonly archive: Blob;
  readonly digest: string;
  readonly games: readonly string[];
  readonly entries: readonly ZipEntry[];
}

async function database(signal?: AbortSignal): Promise<IDBDatabase> {
  return openIdbDatabase(DATABASE, {
    version: 1,
    upgrade: ({ database }) => { database.createObjectStore(STORE); },
    ...(signal ? { signal } : {}),
  });
}

async function entriesFor(archive: Blob, signal?: AbortSignal): Promise<ZipEntry[]> {
  return openZip(archive, { ...(signal ? { signal } : {}), maxBytes: MAX_ARCHIVE_BYTES, maxEntries: 65535 });
}

// Installed games may still refer to a folder by its former filename decoding.
function resolvePrefix(entries: readonly ZipEntry[], prefix: string): string {
  if (!prefix || entries.some(entry => entry.path.startsWith(prefix + "/"))) return prefix;
  const entry = entries.find(entry => entry.previousPath?.startsWith(prefix + "/"));
  return entry ? entry.path.split("/").slice(0, prefix.split("/").length).join("/") : prefix;
}

export async function inspectGameZip(file: File, signal: AbortSignal, progress: (percent: number) => void): Promise<InspectedGameZip> {
  signal?.throwIfAborted();
  if (file.size > MAX_ARCHIVE_BYTES) throw new Error("ZIP archive exceeds 1 GiB");
  const reader = file.stream().getReader();
  const chunks: Blob[] = [];
  const hash = new Sha256();
  let bytes = 0;
  let percent = 0;
  const checkpoint = timeBudget();
  try {
    while (true) {
      signal?.throwIfAborted();
      const part = await reader.read();
      if (part.done) break;
      hash.update(part.value);
      bytes += part.value.byteLength;
      const next = Math.floor(100 * bytes / file.size);
      if (next > percent) {
        percent = next;
        progress(percent);
      }
      chunks.push(new Blob([part.value as Uint8Array<ArrayBuffer>]));
      await checkpoint(signal);
    }
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  signal?.throwIfAborted();
  if (bytes !== file.size) throw new Error("Incomplete ZIP read");
  const archive = new Blob(chunks, { type: "application/zip" });
  const digest = digestHex(hash.digest());
  const entries = await entriesFor(archive, signal);
  const candidates = await findGames(zipDirectory(entries), signal);
  const roots = new Set<string>();
  for (const { path } of entries) {
    if (!/\.erb$/i.test(path) || /(?:^|\/)(extensions|sav|\.git|node_modules)\//i.test(path)) continue;
    let parent = path;
    while (parent) {
      parent = parent.slice(0, Math.max(0, parent.lastIndexOf("/")));
      if (roots.has(parent)) break;
      roots.add(parent);
    }
  }
  const games = candidates.filter(prefix => roots.has(prefix));
  if (!games.length) throw new Error("No game found in ZIP");
  return { name: file.name, archive, digest, games, entries };
}

export async function listGameZips(): Promise<GameZip[]> {
  const db = await database();
  try {
    const games = await runIdbTransaction<GameZip[]>(db, STORE, "readonly", store => store.getAll());
    return (games ?? []).filter(game => game.archive instanceof Blob);
  } finally { db.close(); }
}

export async function installGameZip(inspected: InspectedGameZip, prefix: string, options: { updateId?: string; external?: FileSystemDirectoryHandle; signal?: AbortSignal } = {}): Promise<GameZip> {
  if (!inspected.games.includes(prefix)) throw new Error("Invalid ZIP game selection");
  if (options.updateId) {
    const existing = (await listGameZips()).find(game => game.id === options.updateId);
    if (!existing) throw new Error("ZIP game is no longer installed.");
    const provider = new ZipFileProvider(existing.id, inspected.entries, prefix, inspected.digest, existing.external);
    await provider.validateTree(options.signal);
  }
  const db = await database(options.signal);
  try {
    let result: GameZip | undefined;
    await runIdbTransaction(db, STORE, "readwrite", store => {
      const request = store.getAll();
      request.onsuccess = () => {
        const records = request.result as GameZip[];
        const matches = records.filter(item => item.digest === inspected.digest && resolvePrefix(inspected.entries, item.prefix) === prefix);
        const installed = matches.find(item => item.archive);
        if (installed && installed.id !== options.updateId) {
          if (!options.updateId) result = installed;
          return;
        }
        // An update can leave several removed games associated with the same archive.
        const existing = options.updateId
          ? records.find(item => item.id === options.updateId)
          : matches.sort((a, b) => (b.removedAt ?? 0) - (a.removedAt ?? 0))[0];
        if (options.updateId && !existing?.archive) { request.transaction!.abort(); return; }
        const external = existing ? existing.external : options.external;
        result = {
          id: existing?.id ?? crypto.randomUUID(),
          name: inspected.name,
          digest: inspected.digest,
          prefix,
          archive: inspected.archive,
          ...(external && { external }),
        };
        store.put(result, result.id);
      };
    }, options.signal);
    if (!result) throw new Error("This ZIP already belongs to another game. Select it from the library.");
    return result;
  } finally { db.close(); }
}

export async function openGameZip(id: string, signal?: AbortSignal): Promise<{ game: GameZip; provider: ZipFileProvider }> {
  const db = await database(signal);
  let game: GameZip | undefined;
  try { game = await runIdbTransaction<GameZip>(db, STORE, "readonly", store => store.get(id), signal); }
  finally { db.close(); }
  if (!game?.archive) throw new Error("ZIP game is not installed");
  const entries = await entriesFor(game.archive, signal);
  const prefix = resolvePrefix(entries, game.prefix);
  return { game: { ...game, prefix }, provider: new ZipFileProvider(game.id, entries, prefix, game.digest, game.external) };
}

export async function removeGameZip(id: string): Promise<void> {
  const db = await database();
  try {
    await runIdbTransaction(db, STORE, "readwrite", store => {
      const request = store.get(id);
      request.onsuccess = () => {
        if (request.result?.archive) store.put({ ...request.result, archive: null, removedAt: Date.now() }, id);
      };
    });
  } finally { db.close(); }
}
