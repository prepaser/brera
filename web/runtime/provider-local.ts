import { equalBytes } from "./provider-digest.js";
import {
  READ_WRITE_CAPABILITIES,
  type FileProvider,
  type ProviderEntry,
  type ProviderReader,
  type ScanBatch,
  type ScanBatchOptions,
  type ProviderProgressObserver,
} from "./provider-types.js";
import {
  compareEntries,
  joinPath,
  localParent,
  pathParts,
} from "./provider-paths.js";
import {
  fileReadLimit,
  assertFileWriteSize,
} from "./provider-policy.js";
import { isProjectFile } from "./provider-project.js";
import { MAX_PROJECT_DIRECTORIES, MAX_PROJECT_FILES } from "./project-scan-policy.js";
import { MAX_RESOURCE_FILES } from "./resource-limits.js";
import {
  providerPhysicalLockIdentity,
  registerLocalIdentity,
  withLocalParentCreationLock,
  withLocalPhysicalWriteLock,
} from "./provider-locks.js";
import {
  localFileSnapshot,
  isResourceFile,
  readBoundedFile,
  sameLocalEntry,
  writeLocalFileHandle,
  writeLocalFileHandleIfUnchanged,
} from "./provider-internals.js";

interface LocalHandles {
  directories: Map<string, Promise<FileSystemDirectoryHandle>>;
  files?: Map<string, FileSystemFileHandle>;
  resources?: boolean;
}

type LocalDirectory = FileSystemDirectoryHandle & {
  entries(): AsyncIterableIterator<[string, LocalDirectory | FileSystemFileHandle]>;
};

const SMALL_FILE_BYTES = 128 * 1024;
const FILES_PER_READ = 8;
const SLOW_READ_MS = 80;

function isScopedResourceFile(path: string): boolean {
  for (;;) {
    if (isResourceFile(path)) return true;
    const separator = path.indexOf("/");
    if (separator < 0) return false;
    path = path.slice(separator + 1);
  }
}

interface PendingFile {
  file: File;
  size: number;
  resolve: (data: Uint8Array) => void;
  reject: (error: unknown) => void;
}

function scanReads(
  open: (path: string, signal?: AbortSignal) => Promise<File | null>,
  identity: string,
  { onRead, localSources }: ScanBatchOptions,
): ProviderReader["readFile"] {
  const cache = localSources?.folder(identity);
  let opening = 0;
  let groupFiles = true;
  let pending: PendingFile[] = [];
  return async (path, signal) => {
    const folder = cache && await cache;
    const start = performance.now();
    let opened: number;
    let source: File;
    let data: Promise<Uint8Array>;
    opening++;
    try {
      const file = await open(path, signal);
      if (!file) return null;
      opened = performance.now();
      if (opened - start >= SLOW_READ_MS) groupFiles = false;
      const cached = folder?.lookup(path, file);
      if (cached) {
        onRead?.(opened - start, 0, true, 0);
        return cached;
      }
      source = file;
      const size = file.size;
      // A composite Blob can serialize slow file reads within each group.
      data = groupFiles && size <= SMALL_FILE_BYTES && file instanceof Blob
        ? new Promise((resolve, reject) => pending.push({ file, size, resolve, reject }))
        : readBoundedFile(file, path, fileReadLimit(path));
    } finally {
      // Flush partial groups before awaiting their reads. No timer or extra concurrent opens.
      opening--;
      if (pending.length && (!groupFiles || !opening || pending.length === FILES_PER_READ)) {
        const group = pending;
        pending = [];
        void readGroup(group);
      }
    }
    const result = await data;
    signal?.throwIfAborted();
    const dataMs = performance.now() - opened;
    if (source.size <= SMALL_FILE_BYTES && dataMs >= SLOW_READ_MS) groupFiles = false;
    const retained = folder?.remember(path, source, result) ?? result;
    onRead?.(opened - start, dataMs, false, result.byteLength);
    return retained;
  };
}

async function readGroup(group: PendingFile[]): Promise<void> {
  try {
    const blob = group.length === 1 ? group[0]!.file : new Blob(group.map(item => item.file));
    const data = new Uint8Array(await blob.arrayBuffer());
    if (data.length !== group.reduce((n, item) => n + item.size, 0)) throw new Error("Incomplete project read");
    let offset = 0;
    for (const { size, resolve } of group) {
      resolve(data.subarray(offset, offset + size));
      offset += size;
    }
  } catch (error) {
    for (const { reject } of group) reject(error);
  }
}

export class LocalFileProvider implements FileProvider {
  readonly kind = "local";
  readonly capabilities = READ_WRITE_CAPABILITIES;
  readonly identity: string;
  readonly writable = true;
  readonly #root: FileSystemDirectoryHandle;

  constructor(root: FileSystemDirectoryHandle) {
    this.#root = root;
    this.identity = registerLocalIdentity(root);
  }

  list(path: string, signal?: AbortSignal, _onProgress?: ProviderProgressObserver): Promise<ProviderEntry[]> {
    return this.listLocal(path, signal);
  }

  private async listLocal(
    path: string,
    signal?: AbortSignal,
    handles?: LocalHandles,
    onEntry?: () => void,
  ): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    try {
      const directory = await this.directory(pathParts(path, true), handles);
      signal?.throwIfAborted();
      const entries: ProviderEntry[] = [];
      for await (const [name, handle] of (directory as LocalDirectory).entries()) {
        signal?.throwIfAborted();
        const literalBackslash = name.includes("\\");
        const child = literalBackslash ? (path ? `${path}/${name}` : name) : joinPath(path, name);
        entries.push({ path: child, directory: handle.kind === "directory", ...(literalBackslash ? { literalBackslash: true } : {}) });
        if (handles && !literalBackslash) {
          if (handle.kind === "directory") {
            if (handles.directories.size < MAX_PROJECT_DIRECTORIES && typeof handle.entries === "function") {
              handles.directories.set(child, Promise.resolve(handle));
            }
          } else if (handles.files && typeof handle.getFile === "function") {
            const limit = handles.resources ? MAX_RESOURCE_FILES : MAX_PROJECT_FILES;
            if (handles.files.size < limit && (handles.resources ? isScopedResourceFile(child) : isProjectFile(child))) {
              handles.files.set(child, handle);
            }
          }
        }
        onEntry?.();
      }
      return entries.sort(compareEntries);
    } catch (error) {
      if (error instanceof DOMException && error.name === "NotFoundError") return [];
      throw error;
    }
  }

  private directory(parts: readonly string[], handles?: LocalHandles): Promise<FileSystemDirectoryHandle> {
    const cached = handles?.directories.get(parts.join("/"));
    if (cached) return cached;
    let pending = Promise.resolve(this.#root);
    let path = "";
    for (const part of parts) {
      path = path ? `${path}/${part}` : part;
      const next = handles?.directories.get(path);
      if (next) {
        pending = next;
      } else {
        pending = pending.then(parent => parent.getDirectoryHandle(part));
        if (handles && handles.directories.size < MAX_PROJECT_DIRECTORIES) handles.directories.set(path, pending);
      }
    }
    return pending;
  }

  createReadBatch(): ProviderReader {
    // Verification must resolve replacements independently of the scanned tree.
    const handles: LocalHandles = { directories: new Map() };
    return {
      readFile: (path, signal) => this.readLocalFile(path, signal, handles),
      openFile: (path, signal) => this.withLocalFile(path, signal, file => file, handles),
    };
  }

  createScanBatch(options: ScanBatchOptions = {}): ScanBatch {
    // Verification must resolve replacements independently of the scanned tree.
    const handles: LocalHandles = { directories: new Map() };
    if (options.includeResources || options.includeFiles !== false) handles.files = new Map();
    if (options.includeResources) handles.resources = true;
    const { localSources } = options;
    const openFile = (path: string, signal?: AbortSignal) => this.withLocalFile(path, signal, file => file, handles);
    const readFile = scanReads(openFile, this.identity, options);
    return {
      list: (path, signal) => this.listLocal(path, signal, handles, options.onEntry),
      readFile,
      openFile,
      ...(localSources && {
        readFileWithReceipt: async (path, request = {}) => {
          const data = await readFile(path, request.signal);
          request.signal?.throwIfAborted();
          return { data, digest: data ? await localSources.digest(data) : "missing" };
        },
      }),
    };
  }

  readFile(path: string, signal?: AbortSignal, _onProgress?: ProviderProgressObserver): Promise<Uint8Array | null> {
    return this.readLocalFile(path, signal);
  }

  private readLocalFile(path: string, signal?: AbortSignal, handles?: LocalHandles) {
    return this.withLocalFile(path, signal, file => readBoundedFile(file, path, fileReadLimit(path)), handles);
  }

  openFile(path: string, signal?: AbortSignal): Promise<File | null> {
    return this.withLocalFile(path, signal, file => {
      if (file.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
      return file;
    });
  }

  private async withLocalFile<T>(
    path: string,
    signal: AbortSignal | undefined,
    read: (file: File) => T | Promise<T>,
    handles?: LocalHandles,
  ): Promise<T | null> {
    signal?.throwIfAborted();
    const listed = handles?.files?.get(path);
    try {
      let handle = listed;
      if (!handle) {
        const parts = pathParts(path);
        const name = parts.pop()!;
        const directory = await this.directory(parts, handles);
        signal?.throwIfAborted();
        handle = await directory.getFileHandle(name);
      }
      const file = await handle.getFile();
      signal?.throwIfAborted();
      const result = await read(file);
      signal?.throwIfAborted();
      return result;
    } catch (error) {
      if (listed && error instanceof DOMException && (error.name === "NotFoundError" || error.name === "NotReadableError")) {
        handles!.files!.delete(path);
        return this.withLocalFile(path, signal, read);
      }
      if (error instanceof DOMException && error.name === "NotFoundError") return null;
      throw error;
    }
  }

  readFileForWrite(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return this.readFile(path, signal);
  }

  async writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    await this.withWriteLock(path, signal, true, undefined, (assertOwned) =>
      this.writeFileWithGuard(path, data, signal, assertOwned));
  }

  async writeFileIfUnchanged(
    path: string,
    data: Uint8Array,
    expected: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    return this.withWriteLock(path, signal, false, false, async (assertOwned) => {
      signal?.throwIfAborted();
      const current = await localFileSnapshot(this.#root, path);
      signal?.throwIfAborted();
      if (!current || !equalBytes(current.data, expected)) return false;
      const confirmed = await localFileSnapshot(this.#root, path);
      if (
        !confirmed ||
        !equalBytes(confirmed.data, expected) ||
        !await sameLocalEntry(current.directory, confirmed.directory) ||
        !await sameLocalEntry(current.file, confirmed.file)
      ) return false;
      return await writeLocalFileHandleIfUnchanged(
        confirmed.file,
        data,
        expected,
        path,
        signal,
        assertOwned,
      );
    });
  }

  async writeFileIfMissing(path: string, data: Uint8Array, signal?: AbortSignal): Promise<boolean> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    return this.withWriteLock(path, signal, true, false, async (assertOwned) => {
      signal?.throwIfAborted();
      if (await this.readFile(path)) return false;
      signal?.throwIfAborted();
      await this.writeFileWithGuard(path, data, signal, assertOwned);
      return true;
    });
  }

  async deleteFileIfUnchanged(
    path: string,
    expected: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean> {
    return this.withWriteLock(path, signal, false, false, async (assertOwned) => {
      signal?.throwIfAborted();
      const current = await localFileSnapshot(this.#root, path);
      if (!current || !equalBytes(current.data, expected)) return false;
      const confirmed = await localFileSnapshot(this.#root, path);
      if (
        !confirmed ||
        !equalBytes(confirmed.data, expected) ||
        !await sameLocalEntry(current.directory, confirmed.directory) ||
        !await sameLocalEntry(current.file, confirmed.file)
      ) return false;
      await assertOwned();
      const final = await localFileSnapshot(this.#root, path);
      if (
        !final ||
        !equalBytes(final.data, expected) ||
        !await sameLocalEntry(confirmed.directory, final.directory) ||
        !await sameLocalEntry(confirmed.file, final.file)
      ) return false;
      await assertOwned();
      await final.directory.removeEntry(final.name);
      return await this.readFile(path) === null;
    });
  }

  private async withWriteLock<T>(
    path: string,
    signal: AbortSignal | undefined,
    createParent: boolean,
    missing: T,
    operation: (assertOwned: () => Promise<void>) => Promise<T>,
  ): Promise<T> {
    const parts = pathParts(path);
    let parent: FileSystemDirectoryHandle;
    let name: string;
    try {
      ({ directory: parent, name } = await localParent(this.#root, parts, false));
    } catch (error) {
      if (error instanceof DOMException && error.name === "NotFoundError") {
        if (!createParent) return missing;
        ({ directory: parent, name } = await withLocalParentCreationLock(
          async (assertOwned) => {
            await assertOwned();
            const result = await localParent(this.#root, parts, true);
            await assertOwned();
            return result;
          }, signal,
        ));
      } else {
        throw error;
      }
    }
    signal?.throwIfAborted();
    const root = await providerPhysicalLockIdentity(this.identity, signal);
    return withLocalPhysicalWriteLock(this.#root, root, parent, name, path, async (assertOwned) => {
      signal?.throwIfAborted();
      let current: FileSystemDirectoryHandle;
      try { ({ directory: current } = await localParent(this.#root, parts, false)); }
      catch (error) {
        if (error instanceof DOMException && error.name === "NotFoundError") {
          if (!createParent) return missing;
          throw new Error(`parent directory changed during write: ${path}`, { cause: error });
        }
        throw error;
      }
      if (!await sameLocalEntry(parent, current)) {
        throw new Error(`parent directory changed during write: ${path}`);
      }
      return operation(assertOwned);
    }, signal);
  }

  private async writeFileWithGuard(
    path: string,
    data: Uint8Array,
    signal: AbortSignal | undefined,
    assertOwned: () => Promise<void>,
  ): Promise<void> {
    signal?.throwIfAborted();
    const { directory, name } = await localParent(this.#root, pathParts(path), true);
    signal?.throwIfAborted();
    const file = await directory.getFileHandle(name, { create: true });
    await writeLocalFileHandle(file, data, signal, assertOwned);
  }

  writeFileAtomic(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    return this.withWriteLock(path, signal, true, undefined, (assertOwned) =>
      this.writeFileWithGuard(path, data, signal, assertOwned));
  }

  async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    await this.withWriteLock(path, signal, false, undefined, async (assertOwned) => {
      try {
        const { directory, name } = await localParent(this.#root, pathParts(path), false);
        signal?.throwIfAborted();
        await assertOwned();
        await directory.removeEntry(name);
      } catch (error) {
        if (error instanceof DOMException && error.name === "NotFoundError") return;
        throw error;
      }
    });
  }

}
