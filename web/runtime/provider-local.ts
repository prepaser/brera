import {
  READ_WRITE_CAPABILITIES,
  type FileProvider,
  type ProviderEntry,
  type ProviderReader,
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
} from "./provider-http.js";
import {
  providerPhysicalLockIdentity,
  registerLocalIdentity,
  withLocalParentCreationLock,
  withLocalPhysicalWriteLock,
} from "./provider-locks.js";
import {
  equalBytes,
  localFileSnapshot,
  readBoundedFile,
  sameLocalEntry,
  writeLocalFileHandle,
  writeLocalFileHandleIfUnchanged,
} from "./provider-internals.js";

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

  async list(path: string, signal?: AbortSignal, _onProgress?: ProviderProgressObserver): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    try {
      const directory = await this.directory(pathParts(path, true));
      const iterable = directory as FileSystemDirectoryHandle & {
        entries(): AsyncIterableIterator<[string, FileSystemHandle]>;
      };
      const entries: ProviderEntry[] = [];
      for await (const [name, handle] of iterable.entries()) {
        signal?.throwIfAborted();
        const literalBackslash = name.includes("\\");
        entries.push({
          path: literalBackslash ? (path ? `${path}/${name}` : name) : joinPath(path, name),
          directory: handle.kind === "directory",
          ...(literalBackslash ? { literalBackslash: true } : {}),
        });
      }
      return entries.sort(compareEntries);
    } catch (error) {
      if (error instanceof DOMException && error.name === "NotFoundError") return [];
      throw error;
    }
  }

  private async directory(parts: readonly string[]): Promise<FileSystemDirectoryHandle> {
    let directory = this.#root;
    for (const part of parts) directory = await directory.getDirectoryHandle(part);
    return directory;
  }

  createReadBatch(): ProviderReader {
    // A fresh map for each scan or verification keeps replaced directories visible on the next pass.
    const parents = new Map<string, Promise<FileSystemDirectoryHandle>>();
    return { readFile: (path, signal) => this.readLocalFile(path, signal, parents) };
  }

  readFile(path: string, signal?: AbortSignal, _onProgress?: ProviderProgressObserver): Promise<Uint8Array | null> {
    return this.readLocalFile(path, signal);
  }

  private readLocalFile(path: string, signal?: AbortSignal, parents?: Map<string, Promise<FileSystemDirectoryHandle>>) {
    return this.withLocalFile(path, signal, file => readBoundedFile(file, path, fileReadLimit(path)), parents);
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
    parents?: Map<string, Promise<FileSystemDirectoryHandle>>,
  ): Promise<T | null> {
    signal?.throwIfAborted();
    const parts = pathParts(path);
    const name = parts.pop()!;
    try {
      const parent = parts.join("/");
      let pending = parents?.get(parent);
      if (!pending) {
        pending = this.directory(parts);
        parents?.set(parent, pending);
      }
      const directory = await pending;
      signal?.throwIfAborted();
      const file = await (await directory.getFileHandle(name)).getFile();
      signal?.throwIfAborted();
      const result = await read(file);
      signal?.throwIfAborted();
      return result;
    } catch (error) {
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
