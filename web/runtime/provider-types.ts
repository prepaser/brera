import type { LocalSourceCache } from "./local-source-cache.js";

export interface ProviderEntry {
  path: string;
  directory: boolean;
  archive?: { readonly digest: string; readonly bytes: number };
  literalBackslash?: boolean;
  invalidUtf8?: boolean;
}

export interface ProviderFile {
  path: string;
  data: Uint8Array;
}

export interface ProviderScanFileReceipt {
  readonly path: string;
  readonly digest: string;
  readonly bytes?: number;
}

export type ProviderScanReceipt =
  | {
      readonly kind: "artifact";
      readonly path: string;
      readonly digest: string;
      readonly origin?: string;
      readonly scope?: string;
      readonly contentDigest?: string;
      readonly etag?: string;
      readonly files?: readonly ProviderScanFileReceipt[];
    }
  | {
      readonly kind: "files";
      readonly files: readonly ProviderScanFileReceipt[];
  };

export interface ProviderSourceRevision {
  readonly revision: string;
  readonly receipt: ProviderScanReceipt;
}

export interface ProviderRequestOptions {
  readonly signal?: AbortSignal;
  readonly onProgress?: (bytes: number) => void;
  readonly expectedDigest?: string;
  readonly localResources?: LocalResourceCache;
}

export interface LocalResourceCache {
  readonly files: WeakMap<FileProvider, Map<string, { size: number; modified: number; digest: string }>>;
  readonly record?: ScanBatchOptions["onRead"];
}

export interface ProviderFileRead {
  readonly data: Uint8Array | null;
  readonly digest: string;
}

export interface ProviderWriteRead {
  readonly data: Uint8Array | null;
  readonly receipt?: object;
}

export type ProviderProgressObserver = (bytes: number) => void;

export type ProviderKind = "local" | "http" | "webdav" | "overlay" | "zip";

const uncertainWriteErrors = new WeakSet<object>();

export function markWriteUncertain(error: unknown): void {
  if (typeof error === "object" && error !== null) uncertainWriteErrors.add(error);
}

export function isWriteUncertain(error: unknown): boolean {
  return typeof error === "object" && error !== null && uncertainWriteErrors.has(error);
}

export class ConditionalWriteUnsupportedError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ConditionalWriteUnsupportedError";
  }
}

export interface ProviderCapabilities {
  readonly list: true;
  readonly read: true;
  readonly write: boolean;
  readonly delete: boolean;
}

export type ProviderReader = Pick<FileProvider, "readFile" | "readFileWithReceipt" | "openFile">;
export type ScanBatch = ProviderReader & Pick<FileProvider, "list">;

export interface ScanBatchOptions {
  verifyOnly?: boolean;
  onEntry?: () => void;
  includeFiles?: boolean;
  includeResources?: boolean;
  onRead?: (openMs: number, dataMs: number, cached: boolean, bytes: number) => void;
  localSources?: LocalSourceCache;
}

export interface FileProvider {
  readonly kind: ProviderKind;
  readonly capabilities: ProviderCapabilities;
  readonly identity: string;
  readonly physicalWriteIdentity?: string;
  readonly writable: boolean;
  list(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<ProviderEntry[]>;
  listForWrite?(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<ProviderEntry[]>;
  resolveUniqueWritePath?(path: string, signal?: AbortSignal): Promise<string | null>;
  checkFileTarget?(path: string, signal?: AbortSignal): Promise<boolean | null>;
  loadProjectFiles?(options?: ProviderRequestOptions): Promise<readonly ProviderFile[] | null>;
  listProjectFiles?(options?: ProviderRequestOptions): Promise<readonly string[] | null>;
  createReadBatch?(): ProviderReader;
  createScanBatch?(options?: ScanBatchOptions): ScanBatch;
  openFile?(path: string, signal?: AbortSignal): Promise<Blob | null>;
  readFile(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<Uint8Array | null>;
  fileExists?(path: string, signal?: AbortSignal): Promise<boolean>;
  readFileWithReceipt?(path: string, options?: ProviderRequestOptions): Promise<ProviderFileRead>;
  readFileForWrite?(path: string, signal?: AbortSignal): Promise<Uint8Array | null>;
  readFileForWriteWithReceipt?(path: string, signal?: AbortSignal): Promise<ProviderWriteRead>;
  writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void>;
  writeFileIfUnchanged?(
    path: string,
    data: Uint8Array,
    expected: Uint8Array,
    signal?: AbortSignal,
    receipt?: object,
  ): Promise<boolean>;
  writeFileIfMissing?(path: string, data: Uint8Array, signal?: AbortSignal): Promise<boolean>;
  deleteFileIfUnchanged?(path: string, expected: Uint8Array, signal?: AbortSignal): Promise<boolean>;
  writeFileAtomic?(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void>;
  restoreFileIfOwned?(
    path: string,
    data: Uint8Array,
    written: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean>;
  releaseFileWriteOwnership?(path: string, written: Uint8Array): void;
  deleteFile(path: string, signal?: AbortSignal): Promise<void>;
  captureSourceRevision?(
    paths: readonly string[],
    options?: ProviderRequestOptions,
  ): Promise<ProviderSourceRevision>;
  captureFileRevision?(
    paths: readonly string[],
    options?: ProviderRequestOptions,
  ): Promise<readonly ProviderScanFileReceipt[]>;
  scanReceipt?(): ProviderScanReceipt | null;
  verifyScanReceipt?(
    receipt: ProviderScanReceipt,
    options?: ProviderRequestOptions,
  ): Promise<boolean>;
  invalidate?(): void;
}

export interface LocalIdentityRecord {
  readonly id: string;
  readonly handle: FileSystemDirectoryHandle;
}

export interface LocalLockRecord {
  readonly name: string;
  readonly owner: string;
  readonly expiresAt: number;
}

export interface OverlayStateRecord {
  readonly key: string;
  readonly scope: string;
  readonly pathKey: string;
  readonly path: string;
  readonly state: "written" | "deleted" | "reserved";
  readonly reservation?: string;
  readonly updatedAt?: number;
  readonly previousState?: "written" | "deleted";
  readonly previousPath?: string;
  readonly transitionState?: "written" | "deleted";
  readonly beforeDigest?: string | null;
  readonly afterDigest?: string | null;
}

export interface WebDavCleanupRecord {
  readonly key: string;
  readonly provider: string;
  readonly path: string;
  readonly target: string;
  readonly etag: string;
  readonly digest: string;
  readonly desiredDigest: string;
  readonly phase: "temporary" | "prepared" | "committed" | "restored" | "ambiguous";
  readonly updatedAt?: number;
  readonly owner?: string;
  readonly leaseUntil?: number;
}

export interface LocalIdentityLockManager {
  request<T>(
    name: string,
    options: { readonly mode: "exclusive" | "shared"; readonly signal?: AbortSignal },
    callback: () => T | PromiseLike<T>,
  ): Promise<T>;
}

export const READ_ONLY_CAPABILITIES: ProviderCapabilities = Object.freeze({
  list: true,
  read: true,
  write: false,
  delete: false,
});

export const READ_WRITE_CAPABILITIES: ProviderCapabilities = Object.freeze({
  list: true,
  read: true,
  write: true,
  delete: true,
});
