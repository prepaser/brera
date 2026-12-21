import {
  compareEntries,
  foldPath,
  normalizePath,
  parentPath,
} from "./provider-paths.js";
import {
  filterScopedProjectFiles,
  filterScopedProjectPaths,
  MAX_PROJECT_ARTIFACT_BYTES,
  ProjectArtifactTooLargeError,
  parseProjectIndex,
  parseProjectPack,
} from "./provider-project.js";
import { mapProviderTasks, sourceReceiptEntries } from "./provider-revision.js";
import { digestBytes as digestProviderBytes, digestRevision as digestProviderRevision } from "./provider-digest.js";
import { LocalFileProvider } from "./provider-local.js";
import { WebDavFileProvider } from "./provider-webdav.js";
import type {
  FileProvider,
  ProviderCapabilities,
  ProviderEntry,
  ProviderFile,
  ProviderFileRead,
  ProviderKind,
  ProviderProgressObserver,
  ProviderRequestOptions,
  ProviderReader,
  ProviderScanFileReceipt,
  ProviderScanReceipt,
  ProviderSourceRevision,
  ProviderWriteRead,
} from "./provider-types.js";

export class ScopedFileProvider implements FileProvider {
  readonly kind: ProviderKind;
  readonly capabilities: ProviderCapabilities;
  readonly identity: string;
  readonly physicalWriteIdentity: string;
  readonly writable: boolean;
  readonly createScanBatch?: NonNullable<FileProvider["createScanBatch"]>;
  readonly createReadBatch?: () => ProviderReader;
  readonly #base: FileProvider;
  readonly #prefix: string;
  #scanReceipt: ProviderScanReceipt | null = null;
  #rootPackScope: { readonly digest: string; readonly contentDigest: string; readonly applicable: boolean } | null = null;
  #childPackDigest: string | null = null;
  readonly listForWrite?: (
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ) => Promise<ProviderEntry[]>;
  readonly readFileForWrite?: (path: string, signal?: AbortSignal) => Promise<Uint8Array | null>;
  readonly readFileForWriteWithReceipt?: (path: string, signal?: AbortSignal) => Promise<ProviderWriteRead>;
  readonly readFileWithReceipt?: (path: string, options?: ProviderRequestOptions) => Promise<ProviderFileRead>;
  readonly writeFileIfUnchanged?: (
    path: string,
    data: Uint8Array,
    expected: Uint8Array,
    signal?: AbortSignal,
    receipt?: object,
  ) => Promise<boolean>;
  readonly writeFileIfMissing?: (path: string, data: Uint8Array, signal?: AbortSignal) => Promise<boolean>;
  readonly deleteFileIfUnchanged?: (path: string, expected: Uint8Array, signal?: AbortSignal) => Promise<boolean>;
  readonly writeFileAtomic?: (path: string, data: Uint8Array, signal?: AbortSignal) => Promise<void>;
  readonly restoreFileIfOwned?: (
    path: string,
    data: Uint8Array,
    written: Uint8Array,
    signal?: AbortSignal,
  ) => Promise<boolean>;
  readonly releaseFileWriteOwnership?: (path: string, written: Uint8Array) => void;
  readonly captureFileRevision?: (
    paths: readonly string[],
    options?: ProviderRequestOptions,
  ) => Promise<readonly ProviderScanFileReceipt[]>;

  get hierarchical(): boolean {
    return this.#base.kind === "zip" || this.#base instanceof LocalFileProvider;
  }

  constructor(base: FileProvider, prefix: string) {
    const relativePrefix = normalizePath(prefix);
    const baseIdentity = base.identity;
    const basePhysicalWriteIdentity = base.physicalWriteIdentity ?? base.identity;
    if (base instanceof ScopedFileProvider) {
      this.#base = base.#base;
      this.#prefix = `${base.#prefix}/${relativePrefix}`;
    } else {
      this.#base = base;
      this.#prefix = relativePrefix;
    }
    this.kind = this.#base.kind;
    this.capabilities = this.#base.capabilities;
    this.identity = `scoped:${baseIdentity}\0${relativePrefix}`;
    this.physicalWriteIdentity = `scoped:${basePhysicalWriteIdentity}\0${relativePrefix}`;
    this.writable = this.#base.writable;
    if (this.#base.createReadBatch) {
      this.createReadBatch = () => this.scopedReader(this.#base.createReadBatch!());
    }
    if (this.#base.createScanBatch) {
      this.createScanBatch = options => {
        const batch = this.#base.createScanBatch!(options);
        return {
          ...this.scopedReader(batch),
          list: (path, signal, onProgress) => this.listScoped(path, batch.list.bind(batch), signal, onProgress),
        };
      };
    }
    if (this.#base.listForWrite) {
      this.listForWrite = (path, signal, onProgress) => this.listScoped(
        path,
        this.#base.listForWrite!,
        signal,
        onProgress,
      );
    }
    if (this.#base.readFileForWrite) {
      this.readFileForWrite = (path, signal) => this.#base.readFileForWrite!(this.scoped(path), signal);
    }
    if (this.#base.readFileForWriteWithReceipt) {
      this.readFileForWriteWithReceipt = (path, signal) => this.#base.readFileForWriteWithReceipt!(this.scoped(path), signal);
    }
    if (this.#base.readFileWithReceipt) {
      this.readFileWithReceipt = (path, options = {}) =>
        this.#base.readFileWithReceipt!(this.scoped(path), options);
    }
    if (this.#base.captureFileRevision) {
      this.captureFileRevision = async (paths, options = {}) => {
        const files = await this.#base.captureFileRevision!(
          paths.map((path) => this.scoped(path)),
          options,
        );
        return files.map((file) => ({
          ...file,
          path: this.relative(file.path) ?? file.path,
        }));
      };
    }
    if (this.#base.writeFileIfUnchanged) {
      this.writeFileIfUnchanged = (path, data, expected, signal, receipt) =>
        this.#base.writeFileIfUnchanged!(this.scoped(path), data, expected, signal, receipt);
    }
    if (this.#base.writeFileIfMissing) {
      this.writeFileIfMissing = (path, data, signal) =>
        this.#base.writeFileIfMissing!(this.scoped(path), data, signal);
    }
    if (this.#base.deleteFileIfUnchanged) {
      this.deleteFileIfUnchanged = (path, expected, signal) =>
        this.#base.deleteFileIfUnchanged!(this.scoped(path), expected, signal);
    }
    if (this.#base.writeFileAtomic) {
      this.writeFileAtomic = (path, data, signal) => this.#base.writeFileAtomic!(this.scoped(path), data, signal);
    }
    if (this.#base.restoreFileIfOwned) {
      this.restoreFileIfOwned = (path, data, written, signal) =>
        this.#base.restoreFileIfOwned!(this.scoped(path), data, written, signal);
    }
    if (this.#base.releaseFileWriteOwnership) {
      this.releaseFileWriteOwnership = (path, written) =>
        this.#base.releaseFileWriteOwnership!(this.scoped(path), written);
    }
  }

  async list(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    return this.listScoped(path, this.#base.list, signal, onProgress);
  }

  private async listScoped(
    path: string,
    list: FileProvider["list"],
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    const requested = normalizePath(path, true);
    const entries = await list.call(this.#base, this.scoped(requested, true), signal, onProgress);
    signal?.throwIfAborted();
    const result: ProviderEntry[] = [];
    for (const entry of entries) {
      const prefix = `${this.#prefix}/`;
      const relative = entry.literalBackslash && foldPath(entry.path).startsWith(foldPath(prefix))
        ? entry.path.slice(prefix.length)
        : this.relative(entry.path);
      if (!relative || foldPath(parentPath(relative)) !== foldPath(requested)) continue;
      result.push({ ...entry, path: relative });
    }
    return result.sort(compareEntries);
  }

  async loadProjectFiles(options: ProviderRequestOptions = {}): Promise<readonly ProviderFile[] | null> {
    options.signal?.throwIfAborted();
    this.#scanReceipt = null;
    if (this.#base instanceof WebDavFileProvider || this.#base.kind === "zip" || this.#base instanceof LocalFileProvider) return null;
    const selected = await this.selectProjectPack(options);
    this.#scanReceipt = selected?.receipt ?? null;
    return selected?.files ?? null;
  }

  private async selectProjectPack(options: ProviderRequestOptions, revisionOnly = false): Promise<{
    readonly files: readonly ProviderFile[];
    readonly receipt: ProviderScanReceipt | null;
  } | null> {
    try {
      const childSource = this.#base as FileProvider & {
        readProjectArtifactWithReceipt?: (
          name: ".brera-project.msgpack",
          options: ProviderRequestOptions,
        ) => Promise<ProviderFileRead>;
      };
      let childMissing = false;
      if (revisionOnly && this.#childPackDigest && childSource.readProjectArtifactWithReceipt) {
        const child = await childSource.readProjectArtifactWithReceipt(
          this.scoped(".brera-project.msgpack") as ".brera-project.msgpack",
          { ...options, expectedDigest: this.#childPackDigest },
        );
        if (child.digest === this.#childPackDigest) {
          return { files: [], receipt: { kind: "artifact", path: ".brera-project.msgpack", digest: child.digest, origin: this.identity } };
        }
        if (child.digest !== "missing") {
          const files = parseProjectPack(child.data!);
          this.#childPackDigest = child.digest;
          return { files, receipt: { kind: "artifact", path: ".brera-project.msgpack", digest: child.digest, origin: this.identity } };
        }
        this.#childPackDigest = null;
        childMissing = true;
      }
      const child = childMissing ? null : await this.readProjectArtifact(".brera-project.msgpack", options);
      if (child) {
        const files = parseProjectPack(child);
        const digest = await digestProviderBytes(child);
        this.#childPackDigest = digest;
        return {
          files,
          receipt: { kind: "artifact", path: ".brera-project.msgpack", digest, origin: this.identity },
        };
      }
      this.#childPackDigest = null;
      const source = this.#base as FileProvider & {
        readProjectArtifactWithReceipt?: (
          name: ".brera-project.msgpack",
          options: ProviderRequestOptions,
        ) => Promise<ProviderFileRead>;
      };
      if (revisionOnly && this.#rootPackScope && source.readProjectArtifactWithReceipt) {
        const root = await source.readProjectArtifactWithReceipt(".brera-project.msgpack", {
          ...options,
          expectedDigest: this.#rootPackScope.digest,
        });
        if (root.digest === "missing") return null;
        if (root.digest !== this.#rootPackScope.digest) {
          const files = filterScopedProjectFiles(parseProjectPack(root.data!), this.#prefix);
          this.#rootPackScope = { digest: root.digest, contentDigest: await scopedContentDigest(files, options.signal), applicable: files.length > 0 };
        }
        return this.#rootPackScope.applicable
          ? { files: [], receipt: { kind: "artifact", path: ".brera-project.msgpack", digest: root.digest, origin: this.#base.identity, scope: this.identity, contentDigest: this.#rootPackScope.contentDigest } }
          : null;
      }
      const root = await this.baseProjectPack(options);
      if (!root) return null;
      const files = filterScopedProjectFiles(root, this.#prefix);
      let receipt = this.baseScanReceipt();
      if (receipt?.kind === "artifact" && receipt.path === ".brera-project.msgpack" && receipt.origin === this.#base.identity) {
        const contentDigest = await scopedContentDigest(files, options.signal);
        this.#rootPackScope = { digest: receipt.digest, contentDigest, applicable: files.length > 0 };
        receipt = { ...receipt, scope: this.identity, contentDigest };
      }
      return files.length ? { files, receipt } : null;
    } catch (error) {
      if (error instanceof ProjectArtifactTooLargeError) return null;
      throw error;
    }
  }

  async listProjectFiles(options: ProviderRequestOptions = {}): Promise<readonly string[] | null> {
    options.signal?.throwIfAborted();
    this.#scanReceipt = null;
    if (this.#base instanceof WebDavFileProvider || this.#base.kind === "zip" || this.#base instanceof LocalFileProvider) return null;
    const selected = await this.selectProjectIndex(options);
    this.#scanReceipt = selected?.receipt ?? null;
    return selected?.paths ?? null;
  }

  private async selectProjectIndex(options: ProviderRequestOptions): Promise<{
    readonly paths: readonly string[];
    readonly receipt: ProviderScanReceipt | null;
  } | null> {
    const child = await this.readProjectArtifact(".brera-project.json", options);
    if (child) {
      const paths = parseProjectIndex(child);
      return {
        paths,
        receipt: { kind: "artifact", path: ".brera-project.json", digest: await digestProviderBytes(child), origin: this.identity },
      };
    }
    const root = await this.baseProjectIndex(options);
    if (!root) return null;
    const paths = filterScopedProjectPaths(root, this.#prefix);
    const receipt = this.baseScanReceipt();
    return paths.length ? {
      paths,
      receipt: receipt?.kind === "artifact"
        ? { ...receipt, scope: this.identity, contentDigest: await scopedContentDigest(paths, options.signal) }
        : receipt,
    } : null;
  }

  private baseScanReceipt(): ProviderScanReceipt | null {
    const receipt = this.#base.scanReceipt?.() ?? null;
    return receipt?.kind === "artifact" && !receipt.origin
      ? { ...receipt, origin: this.#base.identity }
      : receipt;
  }

  readFile(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<Uint8Array | null> {
    return this.#base.readFile(this.scoped(path), signal, onProgress);
  }

  async fileExists(path: string, signal?: AbortSignal): Promise<boolean> {
    const scoped = this.scoped(path);
    if (this.#base.fileExists) return this.#base.fileExists(scoped, signal);
    const entries = await this.#base.list(parentPath(scoped), signal);
    signal?.throwIfAborted();
    return entries.some((entry) => entry.path === scoped && !entry.directory);
  }

  writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    return this.#base.writeFile(this.scoped(path), data, signal);
  }

  deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    return this.#base.deleteFile(this.scoped(path), signal);
  }

  invalidate(): void {
    this.#base.invalidate?.();
    this.#scanReceipt = null;
  }

  scanReceipt(): ProviderScanReceipt | null {
    return this.#scanReceipt;
  }

  async verifyScanReceipt(receipt: ProviderScanReceipt, options: ProviderRequestOptions = {}): Promise<boolean> {
    if (!this.#base.verifyScanReceipt) return false;
    const files = receipt.files?.map((file) => ({ ...file, path: this.scoped(file.path) }));
    if (receipt.kind === "files") {
      return this.#base.verifyScanReceipt({ kind: "files", files: files ?? [] }, options);
    }
    if (receipt.kind === "artifact" && receipt.origin === this.#base.identity) {
      return this.#base.verifyScanReceipt({ ...receipt, ...(files ? { files } : {}) }, options);
    }
    return this.#base.verifyScanReceipt({
      ...receipt,
      path: this.scoped(receipt.path),
      ...(files ? { files } : {}),
    }, options);
  }

  async captureSourceRevision(
    paths: readonly string[],
    options: ProviderRequestOptions = {},
  ): Promise<ProviderSourceRevision> {
    if (this.#base instanceof WebDavFileProvider || this.#base.kind === "zip" || this.#base instanceof LocalFileProvider) {
      const receipt: ProviderScanReceipt = { kind: "files", files: await this.captureScopedFiles(paths, options) };
      return { receipt, revision: await scopedReceiptRevision(receipt) };
    }
    const pack = await this.selectProjectPack(options, true);
    if (pack?.receipt?.kind === "artifact") {
      return { receipt: pack.receipt, revision: await scopedReceiptRevision(pack.receipt) };
    }
    const index = pack ? null : await this.selectProjectIndex(options);
    const files = await this.captureScopedFiles(paths, options);
    const receipt: ProviderScanReceipt = index?.receipt?.kind === "artifact"
      ? { ...index.receipt, files }
      : { kind: "files", files };
    return { receipt, revision: await scopedReceiptRevision(receipt) };
  }

  private async captureScopedFiles(
    paths: readonly string[],
    options: ProviderRequestOptions,
  ): Promise<readonly { readonly path: string; readonly digest: string }[]> {
    if (this.captureFileRevision) return this.captureFileRevision(paths, options);
    const reader = this.createReadBatch?.() ?? this;
    return mapProviderTasks(
      paths,
      8,
      options.signal,
      async (path, signal) => {
        const data = await reader.readFile(path, signal, options.onProgress);
        options.onProgress?.(0);
        return { path, digest: data ? await digestProviderBytes(data) : "missing" };
      },
    );
  }

  private scopedReader(batch: ProviderReader): ProviderReader {
    const reader: ProviderReader = {
      readFile: (path, signal, onProgress) => batch.readFile(this.scoped(path), signal, onProgress),
    };
    if (batch.openFile) reader.openFile = (path, signal) => batch.openFile!(this.scoped(path), signal);
    if (batch.readFileWithReceipt) {
      reader.readFileWithReceipt = (path, options) => batch.readFileWithReceipt!(this.scoped(path), options);
    }
    return reader;
  }

  private scoped(path: string, allowEmpty = false): string {
    const relative = normalizePath(path, allowEmpty);
    return relative ? `${this.#prefix}/${relative}` : this.#prefix;
  }

  private relative(path: string): string | null {
    const normalized = normalizePath(path, true);
    const prefix = `${this.#prefix}/`;
    return foldPath(normalized).startsWith(foldPath(prefix))
      ? normalized.slice(prefix.length)
      : null;
  }

  private async readProjectArtifact(
    name: ".brera-project.json" | ".brera-project.msgpack",
    options: ProviderRequestOptions = {},
  ): Promise<Uint8Array | null> {
    const source = this.#base as FileProvider & {
      readProjectArtifact?: (path: typeof name, options?: ProviderRequestOptions) => Promise<Uint8Array | null>;
    };
    const data = source.readProjectArtifact
      ? await source.readProjectArtifact(this.scoped(name) as typeof name, options)
      : await this.#base.readFile(this.scoped(name), options.signal);
    if (!data) return null;
    if (data.byteLength > MAX_PROJECT_ARTIFACT_BYTES) throw new ProjectArtifactTooLargeError(name);
    return data;
  }

  private async baseProjectPack(options: ProviderRequestOptions = {}): Promise<readonly ProviderFile[] | null> {
    return this.#base.loadProjectFiles?.(options) ?? null;
  }

  private async baseProjectIndex(options: ProviderRequestOptions = {}): Promise<readonly string[] | null> {
    return this.#base.listProjectFiles?.(options) ?? null;
  }

}

async function scopedReceiptRevision(receipt: ProviderScanReceipt): Promise<string> {
  return digestProviderRevision(sourceReceiptEntries(receipt));
}

async function scopedContentDigest(entries: readonly (string | ProviderFile)[], signal?: AbortSignal): Promise<string> {
  const values = await mapProviderTasks(entries, 8, signal, async (entry) => typeof entry === "string"
    ? entry
    : [entry.path, await digestProviderBytes(entry.data)]);
  return digestProviderBytes(new TextEncoder().encode(JSON.stringify(values)));
}
