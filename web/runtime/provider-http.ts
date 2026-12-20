import { MAX_QUICK_SAVE_BYTES } from "./continuation.js";
import { Sha256, digestHex } from "./sha256.js";
import { MAX_PROJECT_FILES } from "./project-scan-policy.js";
import { MAX_RESOURCE_FILES } from "./resource-limits.js";
import { mapProviderTasks, sourceReceiptEntries } from "./provider-revision.js";
import {
  deduplicate,
  normalizePath,
  normalizedRevisionPaths,
  parentPath,
} from "./provider-paths.js";
import {
  MAX_PROJECT_ARTIFACT_BYTES,
  isProjectFile,
  parseProjectIndex,
  parseProjectPack,
  ProjectArtifactTooLargeError,
} from "./provider-project.js";
import {
  READ_ONLY_CAPABILITIES,
  type FileProvider,
  type ProviderEntry,
  type ProviderFile,
  type ProviderFileRead,
  type ProviderKind,
  type ProviderProgressObserver,
  type ProviderRequestOptions,
  type ProviderScanFileReceipt,
  type ProviderScanReceipt,
  type ProviderSourceRevision,
} from "./provider-types.js";

export const MAX_HTTP_FILE_BYTES = 16 * 1024 * 1024;
export const MAX_SAVE_FILE_BYTES = 256 * 1024 * 1024;
export const MAX_DIRECTORY_RESPONSE_BYTES = 4 * 1024 * 1024;
const REVISION_CONCURRENCY = 8;
const MAX_HTTP_VALIDATORS = MAX_PROJECT_FILES + MAX_RESOURCE_FILES + 512;
const VALIDATOR_RETRY_MS = 30_000;

interface HttpValidator {
  readonly url: string;
  readonly etag: string;
  readonly digest: string;
  readonly bytes?: number;
}

type HttpFetchResult =
  | {
      readonly kind: "response";
      readonly key: string;
      readonly finalUrl: string;
      readonly response: Response;
    }
  | {
      readonly kind: "not-modified";
      readonly digest: string;
    };

function strongEtag(value: string | null): string | null {
  const etag = value?.trim() ?? "";
  return etag && !/^W\//i.test(etag) ? etag : null;
}

export async function digestRevision(entries: readonly string[]): Promise<string> {
  return digestBytes(new TextEncoder().encode(entries.join("\n")));
}

export async function httpReceiptRevision(receipt: ProviderScanReceipt): Promise<string> {
  return digestRevision(sourceReceiptEntries(receipt));
}

export async function digestBytes(data: Uint8Array): Promise<string> {
  const input = data.buffer instanceof ArrayBuffer
    ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    : Uint8Array.from(data);
  const hash = new Uint8Array(
    await crypto.subtle.digest("SHA-256", input),
  );
  return digestHex(hash);
}

export function abortSignalInit(signal?: AbortSignal): { readonly signal: AbortSignal } | object {
  return signal ? { signal } : {};
}

export function cancelResponseBody(response: Response): void {
  try {
    void response.body?.cancel().catch(() => undefined);
  } catch {
    // The body may already be owned by a reader.
  }
}

export function directoryUrl(value: string | URL): URL {
  const url = new URL(value);
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    throw new Error("project URL must use HTTP or HTTPS");
  }
  if (!url.pathname.endsWith("/")) url.pathname += "/";
  url.search = "";
  url.hash = "";
  return url;
}

export async function readBoundedResponse(
  response: Response,
  name: string,
  limit: number,
  onProgress?: (bytes: number) => void,
): Promise<Uint8Array> {
  const length = response.headers.get("content-length");
  if (length && (!/^\d+$/.test(length) || Number(length) > limit)) {
    cancelResponseBody(response);
    throw new Error(`${name} exceeds byte limit`);
  }
  if (!response.body) {
    const data = new Uint8Array(await response.arrayBuffer());
    if (data.byteLength > limit) throw new Error(`${name} exceeds byte limit`);
    onProgress?.(data.byteLength);
    return data;
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) throw new Error(`${name} exceeds byte limit`);
      chunks.push(value);
      onProgress?.(value.byteLength);
    }
  } finally {
    await reader.cancel().catch(() => undefined);
  }
  if (chunks.length === 1 && chunks[0]!.byteLength === chunks[0]!.buffer.byteLength) {
    return chunks[0]!;
  }
  const data = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    data.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return data;
}

export async function digestBoundedResponse(
  response: Response,
  name: string,
  limit: number,
  onProgress?: (bytes: number) => void,
): Promise<string> {
  const length = response.headers.get("content-length");
  if (length && (!/^\d+$/.test(length) || Number(length) > limit)) {
    cancelResponseBody(response);
    throw new Error(`${name} exceeds byte limit`);
  }
  const hash = new Sha256();
  if (!response.body) {
    const data = new Uint8Array(await response.arrayBuffer());
    if (data.byteLength > limit) throw new Error(`${name} exceeds byte limit`);
    onProgress?.(data.byteLength);
    return digestHex(hash.update(data).digest());
  }
  const reader = response.body.getReader();
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) throw new Error(`${name} exceeds byte limit`);
      hash.update(value);
      onProgress?.(value.byteLength);
    }
  } finally {
    await reader.cancel().catch(() => undefined);
  }
  return digestHex(hash.digest());
}

export async function readBoundedTextResponse(
  response: Response,
  name: string,
  limit: number,
  onProgress?: (bytes: number) => void,
): Promise<string> {
  return new TextDecoder().decode(await readBoundedResponse(response, name, limit, onProgress));
}

export function fileReadLimit(path: string): number {
  const normalized = savePath(path);
  if (isQuickSavePath(normalized)) return MAX_QUICK_SAVE_BYTES;
  return /\.(?:sav|dat)$/i.test(normalized) ? MAX_SAVE_FILE_BYTES : MAX_HTTP_FILE_BYTES;
}

export function assertFileWriteSize(path: string, data: Uint8Array): void {
  if (data.byteLength > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
}

export function isQuickSavePath(path: string): boolean {
  return /(?:^|\/)brera_quick(?:_[a-f0-9]{64})?\.brq$/i.test(path);
}

function savePath(path: string): string {
  return normalizePath(path).replace(/\.brera-[^/]+\.tmp(?:\.previous)?$/i, "");
}

export class HttpFileProvider implements FileProvider {
  readonly kind: ProviderKind = "http";
  readonly capabilities = READ_ONLY_CAPABILITIES;
  readonly identity: string;
  protected readonly root: URL;
  readonly #directoryEntries = new Map<string, { entries: ProviderEntry[]; sequence: number }>();
  readonly #directoryRequests = new Map<string, Promise<ProviderEntry[]>>();
  readonly #validators = new Map<string, HttpValidator>();
  readonly #validatorRetry = new Map<string, number>();
  #directoryGeneration = 0;
  #directorySequence = 0;
  #scanReceipt: ProviderScanReceipt | null = null;

  constructor(root: string | URL, identity?: string) {
    this.root = directoryUrl(root);
    this.identity = identity || this.root.href;
  }

  readonly writable: boolean = false;

  invalidate(): void {
    this.#directoryGeneration += 1;
    this.#directoryEntries.clear();
    this.#directoryRequests.clear();
    this.#scanReceipt = null;
  }

  scanReceipt(): ProviderScanReceipt | null {
    return this.#scanReceipt;
  }

  async verifyScanReceipt(
    receipt: ProviderScanReceipt,
    options: ProviderRequestOptions = {},
  ): Promise<boolean> {
    if (receipt.kind === "files") return this.verifyFileReceipts(receipt.files, options);
    const artifact = await this.readProjectArtifactWithReceipt(
      receipt.path as ".brera-project.json" | ".brera-project.msgpack",
      {
        ...(options.signal ? { signal: options.signal } : {}),
        ...(options.onProgress ? { onProgress: options.onProgress } : {}),
        expectedDigest: receipt.digest,
      },
    );
    if (artifact.digest !== receipt.digest) return false;
    return receipt.files ? this.verifyFileReceipts(receipt.files, options) : true;
  }

  private async verifyFileReceipts(
    files: readonly ProviderScanFileReceipt[],
    options: ProviderRequestOptions,
  ): Promise<boolean> {
    const values = await mapProviderTasks(
      files,
      REVISION_CONCURRENCY,
      options.signal,
      async ({ path, digest }, signal) => {
        const file = await this.readFileWithReceipt(path, {
          ...(signal ? { signal } : {}),
          ...(options.onProgress ? { onProgress: options.onProgress } : {}),
          expectedDigest: digest,
        });
        options.onProgress?.(0);
        return file.digest;
      },
    );
    return values.every((value, index) => value === files[index]?.digest);
  }

  async list(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path, true);
    const cached = this.#directoryEntries.get(normalized);
    if (cached) return cached.entries;
    if (signal || onProgress) {
      const generation = this.#directoryGeneration;
      const sequence = ++this.#directorySequence;
      const result = await this.fetchDirectory(normalized, signal, onProgress);
      signal?.throwIfAborted();
      this.publishDirectory(normalized, result, generation, sequence);
      return result;
    }
    let request = this.#directoryRequests.get(normalized);
    if (!request) {
      const generation = this.#directoryGeneration;
      const sequence = ++this.#directorySequence;
      request = this.fetchDirectory(normalized);
      this.#directoryRequests.set(normalized, request);
      void request.then(
        (result) => {
          if (this.#directoryRequests.get(normalized) === request) {
            this.#directoryRequests.delete(normalized);
            this.publishDirectory(normalized, result, generation, sequence);
          }
        },
        () => {
          if (this.#directoryRequests.get(normalized) === request) {
            this.#directoryRequests.delete(normalized);
          }
        },
      );
    }
    return request;
  }

  private publishDirectory(path: string, entries: ProviderEntry[], generation: number, sequence: number): void {
    if (generation !== this.#directoryGeneration || (this.#directoryEntries.get(path)?.sequence ?? 0) > sequence) return;
    this.#directoryEntries.set(path, { entries, sequence });
  }

  private async fetchDirectory(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    const url = this.url(path, true);
    const response = await fetch(url, { cache: "no-store", ...abortSignalInit(signal) });
    if (response.status === 404) {
      cancelResponseBody(response);
      return [];
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`HTTP ${response.status} while listing ${url}`);
    }
    return this.parseDirectoryHtml(
      await readBoundedTextResponse(
        response,
        `directory ${path || "/"}`,
        MAX_DIRECTORY_RESPONSE_BYTES,
        onProgress,
      ),
      path,
    );
  }

  async listProjectFiles(options: ProviderRequestOptions = {}): Promise<readonly string[] | null> {
    this.#scanReceipt = null;
    const data = await this.readProjectArtifact(".brera-project.json", options);
    if (!data) return null;
    const files = parseProjectIndex(data);
    this.#scanReceipt = {
      kind: "artifact",
      path: ".brera-project.json",
      digest: await digestBytes(data),
      origin: this.identity,
    };
    return files;
  }

  async loadProjectFiles(options: ProviderRequestOptions = {}): Promise<readonly ProviderFile[] | null> {
    this.#scanReceipt = null;
    let data: Uint8Array | null;
    try {
      data = await this.readProjectArtifact(".brera-project.msgpack", options);
    } catch (error) {
      if (error instanceof ProjectArtifactTooLargeError) return null;
      throw error;
    }
    if (!data) return null;
    try {
      const files = parseProjectPack(data);
      this.#scanReceipt = {
        kind: "artifact",
        path: ".brera-project.msgpack",
        digest: await digestBytes(data),
        origin: this.identity,
      };
      return files;
    } catch (error) {
      if (error instanceof ProjectArtifactTooLargeError) {
        this.#scanReceipt = null;
        return null;
      }
      throw error;
    }
  }

  async captureSourceRevision(
    paths: readonly string[],
    options: ProviderRequestOptions = {},
  ): Promise<ProviderSourceRevision> {
    let pack: ProviderFileRead;
    try {
      pack = await this.readProjectArtifactDigestWithReceipt(
        ".brera-project.msgpack",
        this.cachedReadOptions(".brera-project.msgpack", options),
      );
    } catch (error) {
      if (!(error instanceof ProjectArtifactTooLargeError)) throw error;
      pack = { data: null, digest: "missing" };
    }
    if (pack.digest !== "missing") {
      const receipt: ProviderScanReceipt = {
        kind: "artifact",
        path: ".brera-project.msgpack",
        digest: pack.digest,
        origin: this.identity,
      };
      return { receipt, revision: await httpReceiptRevision(receipt) };
    }
    const index = await this.readProjectArtifactDigestWithReceipt(
      ".brera-project.json",
      this.cachedReadOptions(".brera-project.json", options),
    );
    if (index.digest !== "missing") {
      const files = await this.captureFiles(paths, options);
      const receipt: ProviderScanReceipt = {
        kind: "artifact",
        path: ".brera-project.json",
        digest: index.digest,
        origin: this.identity,
        files,
      };
      return { receipt, revision: await httpReceiptRevision(receipt) };
    }
    const files = await this.captureFiles(paths, options);
    const receipt: ProviderScanReceipt = { kind: "files", files };
    return { receipt, revision: await httpReceiptRevision(receipt) };
  }

  async captureFileRevision(
    paths: readonly string[],
    options: ProviderRequestOptions = {},
  ): Promise<readonly ProviderScanFileReceipt[]> {
    return this.captureFiles(paths, options);
  }

  private async captureFiles(
    paths: readonly string[],
    options: ProviderRequestOptions,
  ): Promise<readonly { readonly path: string; readonly digest: string }[]> {
    const entries = await mapProviderTasks(
      normalizedRevisionPaths(paths),
      REVISION_CONCURRENCY,
      options.signal,
      async (path, signal) => {
        const key = normalizePath(path);
        const previous = this.#validators.get(key);
        const expectedDigest = previous?.digest;
        let bytes = 0;
        const data = await this.readFileDigestWithReceipt(path, {
          ...(signal ? { signal } : {}),
          onProgress: (delta) => {
            if (delta > 0) bytes += delta;
            options.onProgress?.(delta);
          },
          ...(expectedDigest ? { expectedDigest } : {}),
        });
        options.onProgress?.(0);
        const current = this.#validators.get(key);
        if (bytes > 0 && current?.digest === data.digest) {
          this.#validators.set(key, { ...current, bytes });
        }
        const size = bytes > 0 ? bytes : previous?.digest === data.digest ? previous.bytes : undefined;
        return { path, digest: data.digest, ...(size === undefined ? {} : { bytes: size }) };
      },
    );
    return entries;
  }

  async readProjectArtifact(
    name: ".brera-project.json" | ".brera-project.msgpack",
    options: ProviderRequestOptions = {},
  ): Promise<Uint8Array | null> {
    options.signal?.throwIfAborted();
    try {
      return (await this.readProjectArtifactWithReceipt(name, options)).data;
    } catch (error) {
      if (error instanceof Error && error.message === `${name} exceeds byte limit`) {
        throw new ProjectArtifactTooLargeError(name);
      }
      throw error;
    }
  }

  async readFile(path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver): Promise<Uint8Array | null> {
    signal?.throwIfAborted();
    const response = await fetch(this.url(path, false), {
      cache: "no-store",
      ...abortSignalInit(signal),
    });
    if (response.status === 404) {
      cancelResponseBody(response);
      return null;
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`HTTP ${response.status} while reading ${path}`);
    }
    return readBoundedResponse(response, path, fileReadLimit(path), onProgress);
  }

  async fileExists(path: string, signal?: AbortSignal): Promise<boolean> {
    signal?.throwIfAborted();
    const url = this.url(path, false);
    let response = await fetch(url, { method: "HEAD", cache: "no-store", ...abortSignalInit(signal) });
    if (response.status === 405 || response.status === 501) {
      cancelResponseBody(response);
      response = await fetch(url, { headers: { Range: "bytes=0-0" }, cache: "no-store", ...abortSignalInit(signal) });
    }
    const empty = response.status === 416 && /^bytes\s+\*\/0$/i.test(response.headers.get("content-range") ?? "");
    cancelResponseBody(response);
    signal?.throwIfAborted();
    if (response.status === 404) return false;
    if (!response.ok && !empty) throw new Error(`HTTP ${response.status} while checking ${path}`);
    return true;
  }

  async readFileWithReceipt(path: string, options: ProviderRequestOptions = {}): Promise<ProviderFileRead> {
    return this.readUrlWithReceipt(this.url(path, false), path, fileReadLimit(path), options);
  }

  writeFile(_path: string, _data: Uint8Array, _signal?: AbortSignal): Promise<void> {
    return Promise.reject(new Error("HTTP provider is read-only"));
  }

  deleteFile(_path: string, _signal?: AbortSignal): Promise<void> {
    return Promise.reject(new Error("HTTP provider is read-only"));
  }

  private cachedReadOptions(name: string, options: ProviderRequestOptions): ProviderRequestOptions {
    const expectedDigest = this.#validators.get(normalizePath(name))?.digest;
    return {
      ...(options.signal ? { signal: options.signal } : {}),
      ...(options.onProgress ? { onProgress: options.onProgress } : {}),
      ...(expectedDigest ? { expectedDigest } : {}),
    };
  }

  async readProjectArtifactWithReceipt(
    name: ".brera-project.json" | ".brera-project.msgpack",
    options: ProviderRequestOptions = {},
  ): Promise<ProviderFileRead> {
    try {
      return await this.readUrlWithReceipt(
        this.url(name, false),
        name,
        MAX_PROJECT_ARTIFACT_BYTES,
        options,
      );
    } catch (error) {
      if (error instanceof Error && error.message === `${name} exceeds byte limit`) {
        throw new ProjectArtifactTooLargeError(name);
      }
      throw error;
    }
  }

  private async readProjectArtifactDigestWithReceipt(
    name: ".brera-project.json" | ".brera-project.msgpack",
    options: ProviderRequestOptions = {},
  ): Promise<ProviderFileRead> {
    try {
      return await this.readUrlDigestWithReceipt(
        this.url(name, false),
        name,
        MAX_PROJECT_ARTIFACT_BYTES,
        options,
      );
    } catch (error) {
      if (error instanceof Error && error.message === `${name} exceeds byte limit`) {
        throw new ProjectArtifactTooLargeError(name);
      }
      throw error;
    }
  }

  private readFileDigestWithReceipt(
    path: string,
    options: ProviderRequestOptions = {},
  ): Promise<ProviderFileRead> {
    return this.readUrlDigestWithReceipt(this.url(path, false), path, fileReadLimit(path), options);
  }

  private async readUrlWithReceipt(
    url: URL,
    name: string,
    limit: number,
    options: ProviderRequestOptions,
  ): Promise<ProviderFileRead> {
    const result = await this.fetchWithValidator(url, name, options);
    if (result.kind === "not-modified") return { data: null, digest: result.digest };
    const { key, finalUrl, response } = result;
    if (response.status === 404) {
      cancelResponseBody(response);
      this.#validators.delete(key);
      options.onProgress?.(0);
      return { data: null, digest: "missing" };
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`HTTP ${response.status} while reading ${name}`);
    }
    const data = await readBoundedResponse(response, name, limit, options.onProgress);
    const digest = await digestBytes(data);
    this.rememberValidator(key, finalUrl, response, digest, data.byteLength);
    return { data, digest };
  }

  private async readUrlDigestWithReceipt(
    url: URL,
    name: string,
    limit: number,
    options: ProviderRequestOptions,
  ): Promise<ProviderFileRead> {
    const result = await this.fetchWithValidator(url, name, options);
    if (result.kind === "not-modified") return { data: null, digest: result.digest };
    const { key, finalUrl, response } = result;
    if (response.status === 404) {
      cancelResponseBody(response);
      this.#validators.delete(key);
      options.onProgress?.(0);
      return { data: null, digest: "missing" };
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`HTTP ${response.status} while reading ${name}`);
    }
    const digest = await digestBoundedResponse(response, name, limit, options.onProgress);
    this.rememberValidator(key, finalUrl, response, digest);
    return { data: null, digest };
  }

  private async fetchWithValidator(
    url: URL,
    name: string,
    options: ProviderRequestOptions,
  ): Promise<HttpFetchResult> {
    options.signal?.throwIfAborted();
    const key = normalizePath(name);
    const cached = this.#validators.get(key);
    const requestedUrl = url.href;
    const conditional = cached !== undefined && (this.#validatorRetry.get(url.origin) ?? 0) <= Date.now() &&
      cached.url === requestedUrl &&
      cached.digest === options.expectedDigest;
    const responseHeaders = conditional ? { "If-None-Match": cached.etag } : undefined;
    let response: Response;
    try {
      response = await fetch(url, {
        cache: "no-store",
        ...(responseHeaders ? { headers: responseHeaders } : {}),
        ...abortSignalInit(options.signal),
      });
    } catch (error) {
      if (!conditional || options.signal?.aborted || !(error instanceof TypeError)) throw error;
      response = await fetch(url, { cache: "no-store", ...abortSignalInit(options.signal) });
      if (response.ok) this.#validatorRetry.set(url.origin, Date.now() + VALIDATOR_RETRY_MS);
    }
    let finalUrl = response.url || requestedUrl;
    if (response.status === 304) {
      const responseEtag = strongEtag(response.headers.get("etag"));
      if (conditional && finalUrl === cached.url && responseEtag === cached.etag) {
        cancelResponseBody(response);
        options.onProgress?.(0);
        return { kind: "not-modified", digest: cached.digest };
      }
      cancelResponseBody(response);
      response = await fetch(url, { cache: "no-store", ...abortSignalInit(options.signal) });
      finalUrl = response.url || requestedUrl;
    }
    return { kind: "response", key, finalUrl, response };
  }

  private rememberValidator(key: string, finalUrl: string, response: Response, digest: string, bytes?: number): void {
    const etag = strongEtag(response.headers.get("etag"));
    if (!etag) {
      this.#validators.delete(key);
      return;
    }
    if (!this.#validators.has(key) && this.#validators.size >= MAX_HTTP_VALIDATORS) {
      const oldest = this.#validators.keys().next().value;
      if (typeof oldest === "string") this.#validators.delete(oldest);
    }
    const previous = this.#validators.get(key);
    const size = bytes ?? (previous?.digest === digest ? previous.bytes : undefined);
    this.#validators.set(key, { url: finalUrl, etag, digest, ...(size === undefined ? {} : { bytes: size }) });
  }

  protected relativePath(url: URL, preserveSourceName = false, preserveDirectoryName = false, listingDirectory?: string): string | null {
    if (url.origin !== this.root.origin) return null;
    const root = this.root.pathname;
    let encoded: string;
    if (url.pathname.startsWith(root)) {
      encoded = url.pathname.slice(root.length);
    } else {
      const segments = root.split("/").slice(1, -1);
      const parts = url.pathname.split("/").slice(1);
      if (parts.length <= segments.length) return null;
      try {
        if (segments.some((segment, index) => decodeURIComponent(segment) !== decodeURIComponent(parts[index]!))) return null;
      } catch {
        return null;
      }
      encoded = parts.slice(segments.length).join("/");
    }
    if (/%(?![\da-f]{2})/i.test(encoded)) return null;
    let path: string;
    try {
      path = decodeURIComponent(encoded);
    } catch {
      const parts = encoded.replace(/\/+$/, "").split("/");
      const name = parts.pop() ?? "";
      let parent: string;
      try {
        parent = normalizePath(decodeURIComponent(parts.join("/")), true);
      } catch {
        return null;
      }
      const candidate = name.replace(/%([\da-f]{2})/gi, (encodedByte, hex: string) => {
        const byte = Number.parseInt(hex, 16);
        return byte < 128 ? String.fromCharCode(byte) : encodedByte.toUpperCase();
      });
      if (candidate.includes("/") || candidate.includes("\0")) return null;
      if (listingDirectory !== undefined && parent === listingDirectory &&
        (preserveDirectoryName || (preserveSourceName && isProjectFile(candidate.replaceAll("\\", "_"))))) return `${parent ? `${parent}/` : ""}${candidate}`;
      return null;
    }
    if (path.includes("\\") && (preserveDirectoryName ||
      (preserveSourceName && isProjectFile(path.replaceAll("\\", "_"))))) {
      const physical = path.replace(/^\/+|\/+$/g, "");
      if (physical.split("/").some((part) => part === "." || part === ".." || part.includes("\0"))) return null;
      return physical;
    }
    try {
      return normalizePath(path, true);
    } catch {
      return null;
    }
  }

  protected url(path: string, directory: boolean): URL {
    const normalized = normalizePath(path, true);
    const encoded = normalized.split("/").filter(Boolean).map(encodeURIComponent).join("/");
    return new URL(`${encoded}${directory && encoded ? "/" : ""}`, this.root);
  }

  protected invalidUtf8(url: URL): boolean {
    try {
      decodeURIComponent(url.pathname);
      return false;
    } catch {
      return true;
    }
  }

  private parseDirectoryHtml(html: string, directory: string): ProviderEntry[] {
    const document = new DOMParser().parseFromString(html, "text/html");
    const current = normalizePath(directory, true);
    const entries: ProviderEntry[] = [];
    for (const anchor of document.querySelectorAll<HTMLAnchorElement>("a[href]")) {
      const raw = anchor.getAttribute("href");
      if (!raw || raw.startsWith("?") || raw.startsWith("#")) continue;
      let url: URL;
      try {
        url = new URL(raw, this.url(directory, true));
      } catch {
        continue;
      }
      const isDirectory = url.pathname.endsWith("/");
      const path = this.relativePath(url, true, isDirectory, current);
      if (!path || path === current || parentPath(path) !== current) continue;
      entries.push({
        path,
        directory: isDirectory,
        ...(this.invalidUtf8(url) ? { invalidUtf8: true } : {}),
        ...(path.includes("\\") ? { literalBackslash: true } : {}),
      });
    }
    return deduplicate(entries);
  }
}
