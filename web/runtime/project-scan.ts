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
import { DEFAULT_SCAN_POLICY, MAX_PROJECT_DIRECTORIES, MAX_PROJECT_FILES, SCAN_READ_CONCURRENCY, isProjectExtensionPath, runtimeConfigPaths, scanIncludesFile, scanPolicyFromFiles, type ScanPolicy } from "./project-scan-policy.js";
import { mapProviderTasks } from "./provider-revision.js";
import { digestBytes } from "./provider-digest.js";
import type { ProviderReader, ScanBatch, ScanBatchOptions } from "./provider-types.js";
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

export interface ProjectScanOptions extends Pick<ScanBatchOptions, "localSources"> {
  readonly signal?: AbortSignal;
  readonly onProgress?: (progress: ScanProgress) => void;
  readonly captureInventory?: boolean;
  readonly onLocalRead?: ScanBatchOptions["onRead"];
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
  const local = provider.kind === "local" && options.localSources;
  const onRead: ScanBatchOptions["onRead"] = local ? (open, data, cached, bytes) => {
    if (!cached) progress.localReads++;
    options.onLocalRead?.(open, data, cached, bytes);
  } : options.onLocalRead;
  const batch = provider.createScanBatch?.({
    ...(options.localSources && { localSources: options.localSources }),
    ...(options.onProgress && { onEntry: () => progress.entries(1) }),
    ...(onRead && { onRead }),
  });
  const reader = options.onProgress ? scanReader(batch ?? provider, progress, !!batch) : batch ?? provider;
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
    const output: Array<LoadedProjectFile | null> = [];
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
  const budget = new ProjectScanBudget();
  const receipts = new Map<string, string>();
  const paths: string[] = [];
  if (indexed) {
    const artifact = provider.scanReceipt?.() ?? undefined;
    const initialInventory = await inventory(artifact);
    progress.entries(indexed.length);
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
    const hasStandardRoots = entries.some(({ path }) => /^(?:erb|csv)\//i.test(normalizeScanPath(path)));
    collectPaths(entries, paths, budget, policy, cachedFiles, hasStandardRoots);
    const output = await readSources(reader, paths, progress, budget, receipts, cachedFiles, signal, "indexed");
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
  const hasStandardRoots = standardRoots.length > 0;
  collectPaths(rootEntries, paths, budget, policy, cachedFiles, hasStandardRoots);
  const roots = hasStandardRoots
    ? standardRoots
    : policy.searchSubdirectory ? rootEntries.filter((entry) => entry.directory) : [];
  await walk(reader, roots, paths, progress, budget, signal, policy, cachedFiles, cachedListings, hasStandardRoots);
  for (const file of configFiles) {
    if (parentPath(file.path) && (
      standardRoots.length > 0
        ? !standardRoots.some((root) => isWithinDirectory(file.path, root.path, true))
        : !policy.searchSubdirectory
    )) {
      budget.file(file.path);
      paths.push(file.path);
    }
  }
  const output = await readSources(reader, paths, progress, budget, receipts, cachedFiles, signal, local ? "local" : "loose");
  const bundle = finishBundle(output, policy);
  const receipt = combineReceipt(provider.scanReceipt?.(), fileReceiptFromHashes(receipts));
  progress.stage("complete");
  return { bundle, receipt, inventory: initialInventory };
}

function scanReader(reader: ScanBatch, progress: ScanProgressReporter, tracksEntries: boolean): ScanBatch {
  return {
    async list(path, signal, onProgress) {
      progress.begin("list");
      const entries = await reader.list(path, signal, onProgress);
      progress.directory(tracksEntries ? 0 : entries.length);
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
  paths: string[],
  progress: ScanProgressReporter,
  budget: ProjectScanBudget,
  signal: AbortSignal | undefined,
  policy: ScanPolicy,
  cachedFiles: Map<string, CachedScanFile>,
  cachedListings: Map<string, ProviderEntry[]>,
  hasStandardRoots: boolean,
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

  const collectInLoadOrder = (path: string): void => {
    signal?.throwIfAborted();
    const entries = cachedListings.get(normalizeScanPath(path)) ?? [];
    for (const entry of entries) {
      if (entry.directory && !SKIPPED_DIRECTORIES.has(normalizeScanPath(entry.path).split("/").at(-1)?.toLowerCase() ?? "")) {
        collectInLoadOrder(entry.path);
      }
    }
    collectPaths(entries, paths, budget, policy, cachedFiles, hasStandardRoots);
  };
  for (const root of roots) collectInLoadOrder(root.path);
}

function collectPaths(
  entries: readonly ProviderEntry[],
  paths: string[],
  budget: ProjectScanBudget,
  policy: ScanPolicy,
  cachedFiles: Map<string, CachedScanFile>,
  hasStandardRoots: boolean,
): void {
  for (const entry of entries) {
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
    paths.push(entry.path);
  }
}

function readSources(
  provider: ProviderReader,
  paths: readonly string[],
  progress: ScanProgressReporter,
  budget: ProjectScanBudget,
  receipts: Map<string, string>,
  cachedFiles: Map<string, CachedScanFile>,
  signal: AbortSignal | undefined,
  mode: "indexed" | "local" | "loose",
): Promise<Array<LoadedProjectFile | null>> {
  if (!paths.length) return Promise.resolve([]);
  progress.fileDiscovered(paths.length);
  progress.stage("read");
  const readFile = async (path: string, readSignal?: AbortSignal): Promise<LoadedProjectFile | null> => {
    const read = await readScannedFile(
      provider, path, readSignal, bytes => progress.transferBytes(bytes),
      cachedFiles.get(normalizeScanPath(path)),
    );
    const bytes = read.data;
    if (!bytes && mode === "indexed") throw new Error(`Indexed project file is missing: ${path}`);
    if (bytes) budget.bytes(path, bytes.byteLength);
    receipts.set(path, read.digest ?? (bytes ? await digestBytes(bytes) : "missing"));
    readSignal?.throwIfAborted();
    const file = bytes ? loadProjectFile(path, bytes) : null;
    progress.fileCompleted(read.observedTransfer ? 0 : bytes?.byteLength ?? 0);
    if (!file) return null;
    return file.kind === "data"
      ? { path: file.path, text: file.text }
      : { path: file.path, text: file.text, layer: 0 };
  };
  if (mode !== "local" || paths.length < 128) return mapProviderTasks(paths, SCAN_READ_CONCURRENCY, signal, readFile);
  return readLocalSources(paths, signal, readFile, progress);
}

async function readLocalSources<T>(
  paths: readonly string[],
  signal: AbortSignal | undefined,
  read: (path: string, signal?: AbortSignal) => Promise<T>,
  progress: ScanProgressReporter,
): Promise<T[]> {
  const files: T[] = [];
  const sample = async (count: number, concurrency: number) => {
    const before = progress.localReads;
    const start = performance.now();
    const batch = paths.slice(files.length, files.length + count);
    files.push(...await mapProviderTasks(batch, concurrency, signal, read));
    if (progress.localReads - before < count * 0.75) return undefined;
    return (performance.now() - start) / count;
  };
  let concurrency = SCAN_READ_CONCURRENCY;
  // Skip cached prefixes and allow the reader to leave grouped I/O before measuring.
  let warmup = await sample(concurrency, concurrency);
  while (warmup === undefined && files.length + 128 <= paths.length) {
    warmup = await sample(64, concurrency);
  }
  const baseline = warmup !== undefined && warmup >= 5 ? await sample(concurrency, concurrency) : undefined;
  if (baseline !== undefined && baseline >= 20) {
    // Reduce concurrency only when the completed file rate improves substantially.
    const reduced = await sample(8, 4);
    if (reduced !== undefined && reduced < baseline * 0.8) {
      concurrency = 4;
      const serial = await sample(3, 1);
      if (serial !== undefined && serial < reduced * 0.8) concurrency = 1;
    }
  }
  return files.concat(await mapProviderTasks(paths.slice(files.length), concurrency, signal, read));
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
  localReads = 0;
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

  fileDiscovered(count = 1): void {
    this.#progress.discoveredFiles += count;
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
