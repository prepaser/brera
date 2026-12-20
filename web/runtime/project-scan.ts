import type {
  ProgramBundle,
  ProgramSource,
  ProjectDataFile,
} from "./protocol.js";
import { DEFAULT_COMPATIBILITY_PROFILE } from "./compatibility.generated.js";
import {
  RUNTIME_CONFIG_LAYERS,
} from "./runtime-config.generated.js";
import { abortableHostWait as abortable } from "./runtime-helpers.js";
import {
  LocalFileProvider,
  type FileProvider,
  type ProviderEntry,
  type ProviderFile,
  type ProviderRequestOptions,
  type ProviderScanFileReceipt,
  type ProviderScanReceipt,
} from "./provider.js";
import { decodeProjectText } from "./text-codec.js";
import { DEFAULT_SCAN_POLICY, MAX_PROJECT_DIRECTORIES, MAX_PROJECT_FILES, isProjectExtensionPath, runtimeConfigPaths, scanIncludesFile, scanPolicyFromFiles, type ScanPolicy } from "./project-scan-policy.js";
import { digestBytes } from "./provider-http.js";
import type { ProviderReader, ScanBatch } from "./provider-types.js";
import { providerInventoryRevision } from "./provider-internals.js";
import { foldPath } from "./provider-paths.js";
import {
  PROJECT_DATA_EXTENSIONS as DATA_EXTENSIONS,
  PROJECT_TEXT_EXTENSIONS as TEXT_EXTENSIONS,
  isProjectFile,
  isRuntimeConfigFile,
  normalizeScanPath,
  projectExtension,
} from "./provider-project.js";

const SKIPPED_DIRECTORIES = new Set([".git", ".svn", "node_modules", "sav", ".brera-generator"]);
const SCAN_LIST_CONCURRENCY = 4;
const SCAN_READ_CONCURRENCY = 16;

export { MAX_PROJECT_DIRECTORIES, MAX_PROJECT_FILES } from "./project-scan-policy.js";
export const MAX_PROJECT_SCAN_ENTRIES = 100_000;
export const MAX_PROJECT_SOURCE_BYTES = 256 * 1024 * 1024;

export type ScanStage = "manifest" | "config" | "index" | "packed" | "list" | "read" | "complete";

export interface ScanProgress {
  readonly stage: ScanStage;
  readonly pending: number;
  readonly extension?: boolean;
  readonly completedDirectories: number;
  readonly discoveredEntries: number;
  readonly discoveredFiles: number;
  readonly completedFiles: number;
  readonly processedBytes: number;
}

export interface ProjectScanOptions {
  readonly signal?: AbortSignal;
  readonly onProgress?: (progress: ScanProgress) => void;
  readonly captureInventory?: boolean;
}

export interface ProjectScanResult {
  readonly bundle: ProgramBundle;
  readonly receipt: ProviderScanReceipt;
  readonly inventory: string;
}

interface CachedScanFile {
  readonly data: Uint8Array | null;
  readonly digest?: string;
  readonly observedTransfer?: boolean;
}

interface ScannedFileRead extends CachedScanFile {
  readonly observedTransfer: boolean;
}

type LoadedProjectFile = ProgramSource | ProjectDataFile;

export async function scanLocalProject(
  root: FileSystemDirectoryHandle,
  options: ProjectScanOptions = {},
): Promise<ProgramSource[]> {
  return (await scanLocalBundle(root, options)).sources;
}

export async function scanLocalBundle(
  root: FileSystemDirectoryHandle,
  options: ProjectScanOptions = {},
): Promise<ProgramBundle> {
  return scanProviderBundle(new LocalFileProvider(root), options);
}

export async function scanProviderBundle(
  provider: FileProvider,
  options: ProjectScanOptions = {},
): Promise<ProgramBundle> {
  return (await scanProviderBundleSnapshot(provider, { ...options, captureInventory: false })).bundle;
}

export async function scanProviderBundleSnapshot(
  provider: FileProvider,
  options: ProjectScanOptions = {},
): Promise<ProjectScanResult> {
  const signal = options.signal;
  const progress = new ScanProgressReporter(options.onProgress, signal);
  const output: Array<LoadedProjectFile | null> = [];
  const reader = options.onProgress ? scanReader(provider, progress) : provider.createScanBatch?.() ?? provider;
  const observations = { reader, listings: new Map<string, ProviderEntry[]>(), files: new Map<string, Uint8Array>() };
  if (provider.kind === "http") progress.stage("index");
  signal?.throwIfAborted();
  const inventory = (receipt?: ProviderScanReceipt): Promise<string> =>
    options.captureInventory === false
      ? Promise.resolve("")
      : providerInventoryRevision(provider, [], providerRequestOptions(signal, (bytes) => progress.transferBytes(bytes)), receipt, observations);
  let packedTransferBytes = 0;
  const packedOptions = providerRequestOptions(signal, (bytes) => {
    if (packedTransferBytes === 0) progress.stage("packed");
    packedTransferBytes += bytes;
    progress.transferBytes(bytes);
  });
  const packed = await abortable(
    provider.loadProjectFiles?.(packedOptions) ?? Promise.resolve(null),
    signal,
  );
  if (packed) {
    const artifact = provider.scanReceipt?.() ?? undefined;
    const initialInventory = await inventory(artifact);
    if (packedTransferBytes === 0) progress.stage("packed");
    const candidates = indexedProjectFiles(packed, DEFAULT_SCAN_POLICY);
    const policy = scanPolicyFromFiles(candidates);
    const files = indexedProjectFiles(packed, policy);
    collectLoadedFiles(
      files,
      output,
      new ProjectScanBudget(),
      progress,
      signal,
      packedTransferBytes === 0,
    );
    const bundle = finishBundle(output, policy);
    const receipt = artifact ?? await fileReceipt(files);
    progress.stage("complete");
    return { bundle, receipt, inventory: initialInventory };
  }
  if (packedTransferBytes) progress.stage("index");
  const indexed = await abortable(
    provider.listProjectFiles?.(providerRequestOptions(signal, (bytes) => progress.transferBytes(bytes))) ?? Promise.resolve(null),
    signal,
  );
  if (indexed) {
    const artifact = provider.scanReceipt?.() ?? undefined;
    const initialInventory = await inventory(artifact);
    progress.entries(indexed.length);
    const receipts = new Map<string, string>();
    const cachedFiles = new Map<string, CachedScanFile>();
    const configFiles = await readRuntimeConfigFiles(
      reader,
      runtimeConfigPaths(indexedProjectPaths(indexed, DEFAULT_SCAN_POLICY)),
      signal,
      progress,
      cachedFiles,
      receipts,
    );
    const policy = scanPolicyFromFiles(configFiles);
    const entries = indexedProjectEntries(indexed, policy);
    const reads = new BoundedReadQueue(SCAN_READ_CONCURRENCY, signal);
    try {
      progress.stage("read");
      const hasStandardRoots = entries.some(({ path }) => /^(?:erb|csv)\//i.test(normalizeScanPath(path)));
      await collectFiles(reader, entries, output, reads, progress, new ProjectScanBudget(), signal, receipts, policy, cachedFiles, hasStandardRoots, true);
      await reads.finish();
    } finally {
      reads.abort();
      await reads.settle();
    }
    const bundle = finishBundle(output, policy);
    const receipt = combineReceipt(artifact, fileReceiptFromHashes(receipts));
    progress.stage("complete");
    return { bundle, receipt, inventory: initialInventory };
  }
  const initialInventory = await inventory();
  progress.stage("list");
  const rootEntries = [...(observations.listings.get("") ?? await abortable(
    reader.list("", signal, (bytes) => progress.transferBytes(bytes)), signal,
  ))].sort(compareScanEntries);
  const standardRoots = rootEntries.filter(
    (entry) => entry.directory && !entry.literalBackslash && !entry.invalidUtf8 &&
      /^(erb|csv)$/i.test(normalizeScanPath(entry.path).split("/").at(-1) ?? entry.path),
  );
  const budget = new ProjectScanBudget();
  const receipts = new Map<string, string>();
  const cachedFiles = new Map<string, CachedScanFile>(
    [...observations.files].map(([path, data]) => [normalizeScanPath(path), { data, observedTransfer: true }]),
  );
  const cachedListings = observations.listings;
  const configFiles = await readWalkRuntimeConfigFiles(
    reader,
    rootEntries,
    cachedListings,
    signal,
    progress,
    cachedFiles,
    receipts,
  );
  const policy = scanPolicyFromFiles(configFiles);
  const reads = new BoundedReadQueue(SCAN_READ_CONCURRENCY, signal);
  try {
    await collectFiles(reader, rootEntries, output, reads, progress, budget, signal, receipts, policy, cachedFiles, standardRoots.length > 0);
    const roots = standardRoots.length > 0
      ? standardRoots
      : policy.searchSubdirectory ? rootEntries.filter((entry) => entry.directory) : [];
    await walk(reader, roots, output, reads, progress, budget, signal, receipts, policy, cachedFiles, cachedListings, standardRoots.length > 0);
    await reads.finish();
  } finally {
    reads.abort();
    await reads.settle();
  }
  for (const file of configFiles) {
    if (parentPath(file.path) && (
      standardRoots.length > 0
        ? !standardRoots.some((root) => isWithinDirectory(file.path, root.path, true))
        : !policy.searchSubdirectory
    )) {
      collectLoadedFiles([file], output, budget, progress, signal, false);
    }
  }
  const bundle = finishBundle(output, policy);
  const receipt = combineReceipt(provider.scanReceipt?.(), fileReceiptFromHashes(receipts));
  progress.stage("complete");
  return { bundle, receipt, inventory: initialInventory };
}

function scanReader(provider: FileProvider, progress: ScanProgressReporter): ScanBatch {
  const batch = provider.createScanBatch?.(() => progress.entries(1));
  const reader = batch ?? provider;
  return {
    async list(path, signal, onProgress) {
      progress.begin("list");
      const entries = await (batch ?? provider).list(path, signal, onProgress);
      progress.directory(batch ? 0 : entries.length);
      return entries;
    },
    async readFile(path, signal, onProgress) {
      progress.begin(isRuntimeConfigFile(path) ? "config" : "read");
      const data = await reader.readFile(path, signal, onProgress);
      progress.end();
      return data;
    },
    ...(reader.readFileWithReceipt && {
      async readFileWithReceipt(path: string, options?: ProviderRequestOptions) {
        progress.begin(isRuntimeConfigFile(path) ? "config" : "read");
        const data = await reader.readFileWithReceipt!(path, options);
        progress.end();
        return data;
      },
    }),
  };
}

function finishBundle(
  output: readonly (LoadedProjectFile | null)[],
  policy: ScanPolicy,
): ProgramBundle {
  const allSources = output.filter((file): file is ProgramSource => file !== null && "layer" in file);
  const loadedDataFiles = output.filter(
    (file): file is ProjectDataFile => file !== null && !("layer" in file),
  );
  const selectedConfigPaths = new Set(
    runtimeConfigPaths(
      loadedDataFiles
        .filter((file) => isRuntimeConfigFile(file.path))
        .map(({ path }) => path),
    ).map(normalizeScanPath),
  );
  const dataFiles = uniqueProjectDataFiles(loadedDataFiles.filter((file) =>
    !isRuntimeConfigFile(file.path) || selectedConfigPaths.has(normalizeScanPath(file.path))
  ));
  const hotkey = allSources
    .filter((source) => source.path.toLowerCase() === "hotkey.erb")
    .sort((left, right) => comparePaths(left.path, right.path))[0];
  const hotkeySource = hotkey;
  const sources = hotkeySource
    ? allSources.filter((source) => source !== hotkeySource && !isRootHotkey(source.path))
    : allSources;
  if (policy.sortWithFilename) {
    sources.sort((left, right) =>
      sourceKind(left.path) - sourceKind(right.path) || compareDirectoryFileOrder(left.path, right.path)
    );
    dataFiles.sort((left, right) => compareDirectoryFileOrder(left.path, right.path));
  }
  return {
    profile: DEFAULT_COMPATIBILITY_PROFILE,
    sources,
    dataFiles,
    ...(hotkeySource ? { hotkeySource } : {}),
  };
}

function sourceKind(path: string): number {
  return path.toLowerCase().endsWith(".erh") ? 0 : 1;
}

function isRootHotkey(path: string): boolean {
  return path.toLowerCase() === "hotkey.erb";
}

function uniqueProjectDataFiles(files: readonly ProjectDataFile[]): ProjectDataFile[] {
  const seen = new Set<string>();
  return files.filter(({ path }) => {
    const key = normalizeScanPath(path);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function providerRequestOptions(
  signal: AbortSignal | undefined,
  onProgress: (bytes: number) => void,
): ProviderRequestOptions {
  return signal ? { signal, onProgress } : { onProgress };
}

function indexedProjectEntries(paths: readonly string[], policy: ScanPolicy): ProviderEntry[] {
  const indexed = indexedProjectPaths(paths, policy).filter(isProjectFile);
  if (indexed.length > MAX_PROJECT_FILES) throw projectFileLimitError();
  return indexed.map((path) => ({ path, directory: false }));
}

function indexedProjectFiles(files: readonly ProviderFile[], policy: ScanPolicy): ProviderFile[] {
  const paths = new Set(indexedProjectPaths(files.map(({ path }) => path), policy).filter(isProjectFile));
  if (paths.size > MAX_PROJECT_FILES) throw projectFileLimitError();
  return files.filter(({ path }) => paths.has(path));
}

function indexedProjectPaths(paths: readonly string[], policy: ScanPolicy): string[] {
  const usable = paths.filter((path) => {
    const parts = normalizeScanPath(path).split("/");
    return !isProjectExtensionPath(path) && !parts.slice(0, -1).some((part) => SKIPPED_DIRECTORIES.has(part.toLowerCase()));
  });
  const standard = usable.some((path) => /^(?:erb|csv)\//i.test(normalizeScanPath(path)));
  const configs = new Set(runtimeConfigPaths(usable));
  return usable.filter((path) => {
    if (isRuntimeConfigFile(path)) return configs.has(path);
    const normalized = normalizeScanPath(path);
    if (standard && normalized.includes("/") && !/^(?:erb|csv)\//i.test(normalized)) return false;
    return scanIncludesFile(path, policy, standard);
  });
}

function compareScanEntries(left: ProviderEntry, right: ProviderEntry): number {
  const leftPath = normalizeScanPath(left.path);
  const rightPath = normalizeScanPath(right.path);
  return leftPath < rightPath ? -1 : leftPath > rightPath ? 1 : 0;
}

async function readRuntimeConfigFiles(
  provider: ProviderReader,
  paths: readonly string[],
  signal: AbortSignal | undefined,
  progress: ScanProgressReporter,
  cache: Map<string, CachedScanFile>,
  receipts: Map<string, string>,
): Promise<ProviderFile[]> {
  const files: ProviderFile[] = [];
  for (const path of runtimeConfigPaths(paths)) {
    signal?.throwIfAborted();
    const read = await readScannedFile(provider, path, signal, (bytes) => progress.transferBytes(bytes), cache.get(normalizeScanPath(path)));
    let observedTransfer = read.observedTransfer;
    if (read.data && !observedTransfer) {
      progress.transferBytes(read.data.byteLength);
      observedTransfer = true;
    }
    const digest = read.digest ?? (read.data ? await digestBytes(read.data) : "missing");
    const key = normalizeScanPath(path);
    cache.set(key, { data: read.data, digest, observedTransfer });
    receipts.set(path, digest);
    if (read.data) {
      files.push({ path, data: read.data });
    }
  }
  return files;
}

async function readWalkRuntimeConfigFiles(
  provider: ScanBatch,
  rootEntries: readonly ProviderEntry[],
  cachedListings: Map<string, ProviderEntry[]>,
  signal: AbortSignal | undefined,
  progress: ScanProgressReporter,
  cache: Map<string, CachedScanFile>,
  receipts: Map<string, string>,
): Promise<ProviderFile[]> {
  const paths = rootEntries
    .filter((entry) => !entry.directory && !entry.literalBackslash && !entry.invalidUtf8 && isRuntimeConfigFile(entry.path))
    .map(({ path }) => path);
  const configDirectories = new Set(RUNTIME_CONFIG_LAYERS
    .flatMap(({ path, fallbackPath }) => [path, fallbackPath])
    .filter((path): path is string => Boolean(path?.includes("/")))
    .map((path) => path.split("/", 1)[0]!.toLowerCase()));
  for (const directory of rootEntries) {
    if (!directory.directory || !configDirectories.has(normalizeScanPath(directory.path).toLowerCase())) continue;
    const key = normalizeScanPath(directory.path);
    let entries = cachedListings.get(key);
    if (!entries) {
      entries = await abortable(
        provider.list(directory.path, signal, (bytes) => progress.transferBytes(bytes)),
        signal,
      );
      cachedListings.set(key, entries);
    }
    paths.push(...entries
      .filter((entry) => !entry.directory && !entry.literalBackslash && !entry.invalidUtf8 && isRuntimeConfigFile(entry.path))
      .map(({ path }) => path));
  }
  return readRuntimeConfigFiles(provider, paths, signal, progress, cache, receipts);
}

export function parentPath(path: string): string {
  return normalizeScanPath(path).split("/").slice(0, -1).join("/");
}

export function isWithinDirectory(path: string, directory: string, recursive: boolean): boolean {
  const parent = parentPath(path);
  const normalizedDirectory = foldPath(normalizeScanPath(directory));
  if (!recursive) return foldPath(parent) === normalizedDirectory;
  if (!normalizedDirectory) return true;
  return foldPath(parent) === normalizedDirectory ||
    foldPath(parent).startsWith(`${normalizedDirectory}/`);
}

async function walk(
  provider: ScanBatch,
  roots: readonly ProviderEntry[],
  output: Array<LoadedProjectFile | null>,
  reads: BoundedReadQueue,
  progress: ScanProgressReporter,
  budget: ProjectScanBudget,
  signal?: AbortSignal,
  receipts?: Map<string, string>,
  policy: ScanPolicy = DEFAULT_SCAN_POLICY,
  cachedFiles: Map<string, CachedScanFile> = new Map(),
  cachedListings: Map<string, ProviderEntry[]> = new Map(),
  hasStandardRoots = true,
): Promise<void> {
  const directories: string[] = [];
  for (const entry of roots) enqueueDirectory(entry, directories, budget, policy, hasStandardRoots);
  while (directories.length > 0) {
    signal?.throwIfAborted();
    const batch = directories.splice(0, SCAN_LIST_CONCURRENCY);
    const listed = await Promise.all(batch.map((path) => {
      const cached = cachedListings.get(normalizeScanPath(path));
      return cached ?? abortable(
        provider.list(path, signal, (bytes) => progress.transferBytes(bytes)),
        signal,
      );
    }));
    signal?.throwIfAborted();
    for (let index = 0; index < listed.length; index += 1) {
      const path = batch[index]!;
      const entries = [...listed[index]!].sort(compareScanEntries);
      cachedListings.set(normalizeScanPath(path), entries);
      for (const entry of entries) enqueueDirectory(entry, directories, budget, policy, hasStandardRoots);
    }
  }

  const collectInLoadOrder = async (path: string): Promise<void> => {
    signal?.throwIfAborted();
    const entries = cachedListings.get(normalizeScanPath(path)) ?? [];
    for (const entry of entries) {
      if (entry.directory && !SKIPPED_DIRECTORIES.has(normalizeScanPath(entry.path).split("/").at(-1)?.toLowerCase() ?? "")) {
        await collectInLoadOrder(entry.path);
      }
    }
    await collectFiles(provider, entries, output, reads, progress, budget, signal, receipts, policy, cachedFiles, hasStandardRoots);
  };
  for (const root of roots) await collectInLoadOrder(root.path);
}

async function collectFiles(
  provider: ProviderReader,
  entries: readonly ProviderEntry[],
  output: Array<LoadedProjectFile | null>,
  reads: BoundedReadQueue,
  progress: ScanProgressReporter,
  budget = new ProjectScanBudget(),
  signal?: AbortSignal,
  receipts?: Map<string, string>,
  policy: ScanPolicy = DEFAULT_SCAN_POLICY,
  cachedFiles: Map<string, CachedScanFile> = new Map(),
  hasStandardRoots = false,
  indexed = false,
): Promise<void> {
  for (const entry of entries) {
    signal?.throwIfAborted();
    if (entry.directory) continue;
    budget.entry(entry.path);
    const physicalPath = entry.literalBackslash ? entry.path.replaceAll("\\", "_") : entry.path;
    if (!isProjectFile(physicalPath) || !scanIncludesFile(physicalPath, policy, hasStandardRoots)) continue;
    if (entry.invalidUtf8) {
      throw new Error(`Cannot read project path ${entry.path}: its filename is not valid UTF-8. Rename it using UTF-8.`);
    }
    if (entry.literalBackslash) {
      throw new Error(`Cannot read project path ${entry.path}: its filename contains a backslash. Rename it to continue.`);
    }
    if (isRuntimeConfigFile(entry.path) && !cachedFiles.has(normalizeScanPath(entry.path))) continue;
    budget.file(entry.path);
    progress.fileDiscovered();
    const outputIndex = output.length;
    output.push(null);
    await reads.push(async () => {
      signal?.throwIfAborted();
      const cached = cachedFiles.get(normalizeScanPath(entry.path));
      if (cached) progress.stage("read");
      const read = await readScannedFile(
        provider,
        entry.path,
        reads.signal,
        (bytes) => progress.transferBytes(bytes),
        cached,
      );
      const bytes = read.data;
      reads.signal.throwIfAborted();
      if (!bytes && indexed) throw new Error(`Indexed project file is missing: ${entry.path}`);
      if (bytes) budget.bytes(entry.path, bytes.byteLength);
      if (receipts) receipts.set(entry.path, read.digest ?? (bytes ? await digestBytes(bytes) : "missing"));
      progress.fileCompleted(read.observedTransfer ? 0 : bytes?.byteLength ?? 0);
      const file = bytes ? loadProjectFile(entry.path, bytes) : null;
      if (!file) return;
      output[outputIndex] = file.kind === "data"
        ? { path: file.path, text: file.text }
        : { path: file.path, text: file.text, layer: 0 };
    });
  }
}

async function readScannedFile(
  provider: ProviderReader,
  path: string,
  signal: AbortSignal | undefined,
  onProgress: (bytes: number) => void,
  cached?: CachedScanFile,
): Promise<ScannedFileRead> {
  signal?.throwIfAborted();
  if (cached) {
    return {
      data: cached.data,
      ...(cached.digest === undefined ? {} : { digest: cached.digest }),
      observedTransfer: cached.observedTransfer ?? false,
    };
  }
  let observedTransfer = false;
  const reportTransfer = (bytes: number): void => {
    observedTransfer = true;
    onProgress(bytes);
  };
  const read = provider.readFileWithReceipt
    ? await abortable(
        provider.readFileWithReceipt(path, providerRequestOptions(signal, reportTransfer)),
        signal,
      )
    : {
        data: await abortable(provider.readFile(path, signal, reportTransfer), signal),
        digest: undefined,
      };
  signal?.throwIfAborted();
  return {
    data: read.data,
    ...(read.digest === undefined ? {} : { digest: read.digest }),
    observedTransfer,
  };
}

async function fileReceipt(files: readonly ProviderFile[]): Promise<ProviderScanReceipt> {
  const receipts = new Map<string, string>();
  for (const file of files) receipts.set(file.path, await digestBytes(file.data));
  return fileReceiptFromHashes(receipts);
}

function fileReceiptFromHashes(receipts: ReadonlyMap<string, string>): ProviderScanReceipt {
  const files: ProviderScanFileReceipt[] = [...receipts]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([path, digest]) => ({ path, digest }));
  return { kind: "files", files };
}

function combineReceipt(
  providerReceipt: ProviderScanReceipt | null | undefined,
  fileReceipt: ProviderScanReceipt,
): ProviderScanReceipt {
  if (!providerReceipt || providerReceipt.kind !== "artifact" || fileReceipt.kind !== "files") {
    return providerReceipt ?? fileReceipt;
  }
  return { ...providerReceipt, files: fileReceipt.files };
}

function enqueueDirectory(
  entry: ProviderEntry,
  directories: string[],
  budget: ProjectScanBudget,
  policy: ScanPolicy,
  hasStandardRoots: boolean,
): void {
  if (!entry.directory) return;
  if (isProjectExtensionPath(entry.path)) return;
  const name = (entry.literalBackslash ? entry.path : normalizeScanPath(entry.path)).split("/").at(-1)?.toLowerCase() ?? "";
  if (SKIPPED_DIRECTORIES.has(name)) return;
  if (entry.invalidUtf8) {
    if (policy.searchSubdirectory || hasStandardRoots) {
      throw new Error(`Cannot read project path ${entry.path}: its filename is not valid UTF-8. Rename it using UTF-8.`);
    }
    return;
  }
  if (entry.literalBackslash) {
    if (policy.searchSubdirectory || hasStandardRoots) {
      throw new Error(`Cannot scan project path ${entry.path}: its directory name contains a backslash. Rename it to continue.`);
    }
    return;
  }
  budget.directory(entry.path);
  directories.push(entry.path);
}

function projectFileLimitError(): Error {
  return new Error(`project has more than ${MAX_PROJECT_FILES} files; remove generated files or split the project`);
}

class ProjectScanBudget {
  #directories = 0;
  #entries = 0;
  #files = 0;
  #sourceBytes = 0;

  directory(path: string): void {
    if (++this.#directories > MAX_PROJECT_DIRECTORIES) {
      throw new Error(`project has more than ${MAX_PROJECT_DIRECTORIES} directories (at ${path}); remove generated directories or split the project`);
    }
  }

  entry(path: string): void {
    if (++this.#entries > MAX_PROJECT_SCAN_ENTRIES) {
      throw new Error(`project scan has more than ${MAX_PROJECT_SCAN_ENTRIES} entries (at ${path}); remove generated files or use a project index`);
    }
  }

  file(path: string): void {
    if (++this.#files > MAX_PROJECT_FILES) {
      throw new Error(`${projectFileLimitError().message} (at ${path})`);
    }
  }

  bytes(path: string, bytes: number): void {
    if ((this.#sourceBytes += bytes) > MAX_PROJECT_SOURCE_BYTES) {
      throw new Error(`project source exceeds ${MAX_PROJECT_SOURCE_BYTES} bytes (at ${path})`);
    }
  }
}

function compareStrings(left: string, right: string): number {
  return left < right ? -1 : Number(left > right);
}

function comparePaths(left: string, right: string, compare = compareStrings): number {
  const foldedLeft = left.toLowerCase();
  const foldedRight = right.toLowerCase();
  return compare(foldedLeft, foldedRight) || compare(left, right);
}

export function compareDirectoryFileOrder(left: string, right: string, compare = compareStrings): number {
  const leftParts = normalizeScanPath(left).split("/");
  const rightParts = normalizeScanPath(right).split("/");
  let index = 0;
  while (index < leftParts.length && index < rightParts.length &&
    leftParts[index]!.toLowerCase() === rightParts[index]!.toLowerCase()) {
    if (index + 1 < leftParts.length && index + 1 < rightParts.length) {
      const order = compare(leftParts[index]!, rightParts[index]!);
      if (order) return order;
    }
    index += 1;
  }
  if (index === leftParts.length || index === rightParts.length) {
    return leftParts.length - rightParts.length || compare(left, right);
  }
  const leftFile = index === leftParts.length - 1;
  const rightFile = index === rightParts.length - 1;
  if (leftFile !== rightFile) return leftFile ? -1 : 1;
  return comparePaths(leftParts[index]!, rightParts[index]!, compare);
}

function collectLoadedFiles(
  files: readonly ProviderFile[],
  output: Array<LoadedProjectFile | null>,
  budget: ProjectScanBudget,
  progress: ScanProgressReporter,
  signal?: AbortSignal,
  countBytes = true,
): void {
  const loaded = files.map(({ path, data }) => {
    signal?.throwIfAborted();
    budget.bytes(path, data.byteLength);
    progress.fileDiscovered();
    progress.fileCompleted(countBytes ? data.byteLength : 0);
    return loadProjectFile(path, data);
  });
  for (const file of loaded) {
    if (!file) continue;
    output.push(file.kind === "data"
      ? { path: file.path, text: file.text }
      : { path: file.path, text: file.text, layer: 0 });
  }
}

function loadProjectFile(
  path: string,
  bytes: Uint8Array,
): { kind: "data" | "source"; path: string; text: string } | null {
  const extension = projectExtension(path);
  const config = isRuntimeConfigFile(path);
  if (!config && !DATA_EXTENSIONS.has(extension) && !TEXT_EXTENSIONS.has(extension)) return null;
  return {
    kind: config || DATA_EXTENSIONS.has(extension) ? "data" : "source",
    path,
    text: decodeProjectText(bytes),
  };
}

export class ScanProgressReporter {
  readonly #onProgress: ((progress: ScanProgress) => void) | undefined;
  readonly #signal: AbortSignal | undefined;
  readonly #progress = {
    stage: "index" as ScanStage,
    pending: 0,
    completedDirectories: 0,
    discoveredEntries: 0,
    discoveredFiles: 0,
    completedFiles: 0,
    processedBytes: 0,
  };

  constructor(
    onProgress: ((progress: ScanProgress) => void) | undefined,
    signal?: AbortSignal,
  ) {
    this.#onProgress = onProgress;
    this.#signal = signal;
  }

  stage(stage: ScanStage): void {
    this.#progress.stage = stage;
    this.#emit();
  }

  begin(stage: ScanStage): void {
    this.#progress.pending++;
    this.stage(stage);
  }

  end(): void {
    this.#progress.pending--;
    this.#emit();
  }

  entries(count: number): void {
    this.#progress.discoveredEntries += count;
    this.#emit();
  }

  directory(entryCount: number): void {
    this.#progress.completedDirectories++;
    this.#progress.discoveredEntries += entryCount;
    this.end();
  }

  fileDiscovered(): void {
    this.#progress.discoveredFiles++;
    this.#emit();
  }

  fileCompleted(bytes: number): void {
    this.#progress.completedFiles++;
    this.#progress.processedBytes += bytes;
    this.#emit();
  }

  transferBytes(bytes: number): void {
    if (bytes <= 0) return;
    this.#progress.processedBytes += bytes;
    this.#emit();
  }

  #emit(): void {
    if (this.#signal?.aborted) return;
    this.#onProgress?.({ ...this.#progress });
  }
}

class BoundedReadQueue {
  readonly #limit: number;
  readonly #pending = new Set<Promise<void>>();
  readonly #signal: AbortSignal | undefined;
  readonly #controller = new AbortController();
  readonly signal = this.#controller.signal;
  #removeExternalAbort: (() => void) | undefined;
  #failure: unknown = null;
  #failed = false;

  constructor(limit: number, signal?: AbortSignal) {
    this.#limit = limit;
    this.#signal = signal;
    if (signal) {
      const abort = (): void => this.#controller.abort(signal.reason);
      signal.addEventListener("abort", abort, { once: true });
      this.#removeExternalAbort = () => signal.removeEventListener("abort", abort);
      if (signal.aborted) abort();
    }
  }

  async push(task: () => Promise<void>): Promise<void> {
    this.#signal?.throwIfAborted();
    if (this.#failed) throw this.#failure;
    while (this.#pending.size >= this.#limit) {
      await Promise.race(this.#pending);
      this.#signal?.throwIfAborted();
    }
    if (this.#failed) throw this.#failure;
    let pending!: Promise<void>;
    pending = task()
      .catch((cause: unknown) => {
        if (!this.#failed) {
          this.#failed = true;
          this.#failure = cause;
          this.#controller.abort(cause);
        }
      })
      .finally(() => this.#pending.delete(pending));
    this.#pending.add(pending);
  }

  abort(reason?: unknown): void {
    this.#controller.abort(reason);
    this.#removeExternalAbort?.();
    this.#removeExternalAbort = undefined;
  }

  async finish(): Promise<void> {
    await this.settle();
    if (this.#failed) throw this.#failure;
    this.#signal?.throwIfAborted();
  }

  async settle(): Promise<void> {
    try {
      await Promise.all(this.#pending);
    } finally {
      this.#removeExternalAbort?.();
      this.#removeExternalAbort = undefined;
    }
  }
}
