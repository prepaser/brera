import type { ExtensionReport } from "./extension-report.js";
import { scanProviderBundleSnapshot } from "./project.js";
import { ScopedFileProvider, type FileProvider, type ProviderEntry } from "./provider.js";
import type { ProviderScanFileReceipt, ProviderScanReceipt } from "./provider.js";
import { abortableHostWait } from "./runtime-helpers.js";
import {
  ScanProgressReporter,
  type ProjectScanOptions,
} from "./project-scan.js";
import type { ProgramBundle, ProgramSource, ProjectDataFile } from "./protocol.js";

import { assertExtensionTarget, ExtensionConfigurationError, parseExtensionManifest, validateExtensionSet, type ExtensionManifest } from "./extension-manifest.js";
export { assertExtensionTarget, extensionTargetValues, extensionTargetsMatch, parseExtensionManifest, validateExtensionSet } from "./extension-manifest.js";
export type { ExtensionManifest } from "./extension-manifest.js";

import {
  applyOwnedSourcePatches,
  cloneSource,
  compareUtf8,
  DEFAULT_PATCH_CONTEXT,
  extractSourcePatchDirectives,
  sourcePatchContext,
  validateSourcePatchDirectives,
  type SourceOverlay,
  type SourcePatchContext,
  type SourcePatchDirective,
} from "./extension-patch.js";
export { applySourcePatches, extractSourcePatchDirectives, parseSourcePatchDirectives } from "./extension-patch.js";
export type { SourceOverlay, SourcePatchDirective } from "./extension-patch.js";

export interface LoadedExtension {
  readonly provider: FileProvider;
  readonly packagePath: string;
  readonly manifest: ExtensionManifest;
  readonly rawSources: readonly ProgramSource[];
  readonly rawHotkeySource?: ProgramSource;
  readonly bundle: ProgramBundle;
  readonly overlay: SourceOverlay;
  readonly directives: readonly SourcePatchDirective[];
  readonly scanReceipt?: ProviderScanReceipt;
  readonly scanInventory?: string;
}

export interface ExtensionSource {
  readonly root: FileProvider;
  readonly overrides?: ReadonlyMap<string, ExtensionOverride>;
  readonly automatic?: boolean;
  readonly label?: string;
  readonly frozen?: boolean;
}

export interface LoadedExtensionSource extends ExtensionSource {
  readonly extensions: readonly LoadedExtension[];
  readonly collection: boolean;
  readonly scanMembers: readonly string[];
  readonly scanManifests: ProviderScanReceipt;
}

export interface LoadedExtensionSelection {
  readonly sources: readonly LoadedExtensionSource[];
  readonly extensions: readonly LoadedExtension[];
  readonly collection: boolean;
  readonly signature: string;
}

export async function gameExtensionRoot(provider: FileProvider, signal?: AbortSignal): Promise<FileProvider | null> {
  const matches = (await abortableHostWait(provider.list("", signal), signal)).filter(
    entry => entry.directory && entry.path.toLowerCase() === "extensions",
  );
  if (!matches.length) return null;
  const match = matches.find(entry => entry.path === "extensions") ?? (matches.length === 1 ? matches[0] : null);
  if (!match) throw new Error("Multiple folders match extensions/. Rename the game extension folder to extensions.");
  return new ScopedFileProvider(provider, match.path);
}

export function manifestsOf(selection: LoadedExtensionSelection | null): ExtensionManifest[] {
  return selection?.extensions.map(entry => entry.manifest) ?? [];
}

export function assertExtensionTargets(manifests: readonly ExtensionManifest[], project: ProgramBundle, folderName: string): void {
  for (const manifest of manifests) assertExtensionTarget(manifest, project, folderName);
}

type PreparedExtension = Omit<LoadedExtension, "overlay">;

const COLLECTION_LOAD_CONCURRENCY = 8;

export async function loadExtension(
  provider: FileProvider,
  options: ProjectScanOptions = {},
): Promise<LoadedExtension> {
  const manifestBytes = await readManifestBytes(provider, options);
  if (!manifestBytes) throw new Error("extension.json was not found");
  const manifest = parseExtensionManifest(decodeManifest(manifestBytes));
  if (!manifest.enabled) throw new Error(`extension ${manifest.id} is disabled`);
  return loadExtensionWithManifest(provider, manifest, "", options);
}

export interface ExtensionOverride {
  id?: string;
  enabled?: boolean;
  priority?: number;
}

interface DiscoveredManifest {
  provider: FileProvider;
  packagePath: string;
  bytes: Uint8Array;
}

async function discoverManifests(root: FileProvider, options: ProjectScanOptions, automatic = false) {
  const rootManifest = automatic ? null : await readManifestBytes(root, options);
  if (rootManifest) return {
    collection: false,
    members: ["extension.json"],
    packages: [{ provider: root, packagePath: "", bytes: rootManifest }],
    receipts: [await manifestFileReceipt("extension.json", rootManifest)],
  };
  const progress = new ScanProgressReporter(options.onProgress, options.signal);
  progress.begin("manifest");
  const entries = extensionCollectionEntries(await abortableHostWait(
    root.list("", options.signal, (bytes) => progress.transferBytes(bytes)),
    options.signal,
  ));
  progress.directory(entries.length);
  const found = await mapConcurrent(entries, async entry => {
    const provider = new ScopedFileProvider(root, entry.path);
    const bytes = await readManifestBytes(provider, options);
    return {
      entry,
      provider,
      bytes,
      receipt: await manifestFileReceipt(`${entry.path}/extension.json`, bytes),
    };
  }, options.signal);
  return {
    collection: true,
    members: entries.map(({ path }) => path),
    packages: found.flatMap(({ entry, provider, bytes }): DiscoveredManifest[] =>
      bytes ? [{ provider, packagePath: entry.path, bytes }] : []),
    receipts: [...(automatic ? [] : [await manifestFileReceipt("extension.json", null)]), ...found.map(({ receipt }) => receipt)],
  };
}

export async function discoverExtensionPackages(
  root: FileProvider,
  options: ProjectScanOptions = {},
  automatic = false,
): Promise<{ packagePath: string; manifest: ExtensionManifest }[]> {
  const found = await discoverManifests(root, options, automatic);
  return found.packages.map(({ packagePath, bytes }) => ({
    packagePath,
    manifest: parseExtensionManifest(decodeManifest(bytes), { includeDisabledDetails: true }),
  }));
}

export async function loadExtensionSelection(
  root: FileProvider,
  options: ProjectScanOptions = {},
  overrides?: ReadonlyMap<string, ExtensionOverride>,
): Promise<LoadedExtensionSelection> {
  const selection = await loadExtensionSources([{ root, ...(overrides ? { overrides } : {}) }], options);
  if (!selection) throw new ExtensionConfigurationError("no enabled extension packages were found");
  return selection;
}

export async function discoverEnabledManifests(
  sources: readonly ExtensionSource[],
  options: ProjectScanOptions = {},
): Promise<ExtensionManifest[]> {
  const discovered = await discoverSources(sources, options);
  return discovered.flatMap(({ selected }) => selected).sort(compareExtensions).map(({ manifest }) => manifest);
}

async function discoverSources(sources: readonly ExtensionSource[], options: ProjectScanOptions) {
  return mapConcurrent(sources, async source => {
    const found = await discoverManifests(source.root, options, source.automatic);
    if (!source.automatic && !source.frozen && !found.packages.length) {
      throw new Error("no extension packages were found at the selected source");
    }
    if (source.frozen) {
      for (const [path, override] of source.overrides ?? []) {
        if (override.enabled && !found.packages.some(pkg => pkg.packagePath === path)) {
          throw new ExtensionConfigurationError(`Extension in ${path || "selected folder"} is missing; reconfigure the extension selection`);
        }
      }
    }
    const selected = found.packages.map(pkg => {
      const text = decodeManifest(pkg.bytes);
      const override = source.overrides?.get(pkg.packagePath) ?? (source.frozen ? { enabled: false } : undefined);
      if (override?.id !== undefined) {
        const current = parseExtensionManifest(text, { includeDisabledDetails: true });
        if (current.id !== override.id) {
          throw new ExtensionConfigurationError(`Extension in ${pkg.packagePath || "selected folder"} changed from ${override.id} to ${current.id}; reconfigure the extension selection`);
        }
      }
      const manifest = parseExtensionManifest(text, override);
      return { ...pkg, manifest: source.automatic ? { ...manifest, automatic: true } : manifest };
    }).filter(({ manifest }) => manifest.enabled);
    return { source, found, selected };
  }, options.signal);
}

export async function loadExtensionSources(
  sources: readonly ExtensionSource[],
  options: ProjectScanOptions = {},
): Promise<LoadedExtensionSelection | null> {
  const { onProgress } = options;
  if (onProgress) options = { ...options, onProgress: progress => onProgress({ ...progress, extension: true }) };
  const discovered = await discoverSources(sources, options);
  const selected = discovered.flatMap(({ selected }) => selected).sort(compareExtensions);
  if (!selected.length) return null;
  validateExtensionSet(selected.map(({ manifest }) => manifest));
  const loaded = await mapConcurrent(selected, ({ provider, manifest, packagePath }) =>
    loadExtensionWithManifest(provider, manifest, packagePath, options), options.signal);
  const byPackage = new Map(selected.map((pkg, index) => [pkg, loaded[index]!]));
  const loadedSources = discovered.map(({ source, found, selected }) => ({
    ...source,
    ...(source.overrides ? { overrides: new Map(source.overrides) } : {}),
    collection: found.collection,
    scanMembers: [...found.members],
    scanManifests: fileManifestReceipt(found.receipts),
    extensions: selected.map(pkg => byPackage.get(pkg)!),
  }));
  return extensionSelection(loadedSources);
}

export function extensionCollectionEntries(entries: readonly ProviderEntry[]): ProviderEntry[] {
  return entries.filter((entry) => entry.directory && !entry.literalBackslash && !entry.invalidUtf8)
    .sort((left, right) => compareUtf8(left.path, right.path));
}

async function readManifestBytes(
  provider: FileProvider,
  options: ProjectScanOptions,
): Promise<Uint8Array | null> {
  options.signal?.throwIfAborted();
  const progress = new ScanProgressReporter(options.onProgress, options.signal);
  progress.begin("manifest");
  progress.fileDiscovered();
  let transferred = 0;
  const bytes = await abortableHostWait(
    provider.readFile(
      "extension.json",
      options.signal,
      (value) => {
        transferred += value;
        progress.transferBytes(value);
      },
    ),
    options.signal,
  );
  progress.end();
  if (!bytes) return null;
  if (transferred === 0) progress.transferBytes(bytes.byteLength);
  progress.fileCompleted(0);
  return bytes;
}

async function manifestFileReceipt(path: string, bytes: Uint8Array | null): Promise<ProviderScanFileReceipt> {
  return { path, digest: bytes ? await manifestDigest(bytes) : "missing" };
}

function fileManifestReceipt(files: readonly ProviderScanFileReceipt[]): ProviderScanReceipt {
  return {
    kind: "files",
    files: [...files].sort((left, right) => left.path.localeCompare(right.path)),
  };
}

async function manifestDigest(bytes: Uint8Array): Promise<string> {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", Uint8Array.from(bytes).buffer));
  return [...hash].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function mapConcurrent<T, R>(
  values: readonly T[],
  callback: (value: T) => Promise<R>,
  signal?: AbortSignal,
): Promise<R[]> {
  const results = new Array<R>(values.length);
  let next = 0;
  const worker = async () => {
    for (;;) {
      const index = next;
      next += 1;
      if (index >= values.length) return;
      signal?.throwIfAborted();
      results[index] = await abortableHostWait(callback(values[index]!), signal);
    }
  };
  await Promise.all(Array.from(
    { length: Math.min(COLLECTION_LOAD_CONCURRENCY, values.length) },
    worker,
  ));
  return results;
}

function extensionSelection(sources: readonly LoadedExtensionSource[]): LoadedExtensionSelection {
  const first = sources[0]!;
  const ordered = orderExtensions(sources.flatMap(source => source.extensions));
  return {
    sources,
    extensions: ordered,
    collection: sources.length > 1 || first.collection,
    signature: [
      sources.length === 1 ? (first.collection ? "collection" : "single") : "sources",
      ...ordered.map((extension) =>
        [
          extension.manifest.id,
          extension.manifest.priority,
          extension.packagePath,
          extension.provider.identity,
          ...(extension.manifest.version === undefined ? [] : [extension.manifest.version]),
        ].join("\0")
      ),
    ].join("\n"),
  };
}

async function loadExtensionWithManifest(
  provider: FileProvider,
  manifest: ExtensionManifest,
  packagePath = "",
  options: ProjectScanOptions = {},
): Promise<LoadedExtension> {
  const scanned = await scanProviderBundleSnapshot(provider, options);
  return buildLoadedExtension(
    provider,
    manifest,
    scanned.bundle.profile,
    scanned.bundle.sources,
    scanned.bundle.hotkeySource,
    scanned.bundle.dataFiles ?? [],
    packagePath,
    scanned.receipt,
    scanned.inventory,
  );
}

function buildLoadedExtension(
  provider: FileProvider,
  manifest: ExtensionManifest,
  profile: ProgramBundle["profile"],
  rawSources: readonly ProgramSource[],
  rawHotkeySource: ProgramSource | undefined,
  dataFiles: ProgramBundle["dataFiles"],
  packagePath = "",
  scanReceipt?: ProviderScanReceipt,
  scanInventory?: string,
): LoadedExtension {
  const prepared = buildPreparedExtension(
    provider,
    manifest,
    profile,
    rawSources,
    rawHotkeySource,
    dataFiles,
    packagePath,
    scanReceipt,
    scanInventory,
  );
  return {
    ...prepared,
    overlay: materializeSourceOverlay(prepared),
  };
}

function buildPreparedExtension(
  provider: FileProvider,
  manifest: ExtensionManifest,
  profile: ProgramBundle["profile"],
  rawSources: readonly ProgramSource[],
  rawHotkeySource: ProgramSource | undefined,
  dataFiles: ProgramBundle["dataFiles"],
  packagePath = "",
  scanReceipt?: ProviderScanReceipt,
  scanInventory?: string,
  context: SourcePatchContext = { ...DEFAULT_PATCH_CONTEXT, onlyUnconditional: true },
): PreparedExtension {
  const ownedRawSources = rawSources.map(cloneSource);
  const ownedRawHotkeySource = rawHotkeySource
    ? cloneSource(rawHotkeySource)
    : undefined;
  const directives: SourcePatchDirective[] = [];
  const loadSource = (source: ProgramSource, original = source): ProgramSource => {
    if (context.onlyUnconditional && /^(?:[ \t\u3000]*(?:;[!^#];)?[ \t\u3000]*)\[IF(?:[_\s\]])/im.test(source.text)) {
      return { path: source.path, text: source.text, layer: manifest.priority };
    }
    const extracted = context.headerPatches?.get(original) ?? extractSourcePatchDirectives(source.text, context);
    directives.push(...extracted.directives);
    return {
      path: source.path,
      text: extracted.source,
      layer: manifest.priority,
    };
  };
  const sources = ownedRawSources.map((source, index) => loadSource(source, rawSources[index]));
  const hotkeySource =
    ownedRawHotkeySource && isRootHotkey(ownedRawHotkeySource.path)
      ? loadSource(ownedRawHotkeySource)
      : undefined;
  const bundle: ProgramBundle = {
    profile,
    sources,
    dataFiles: dataFiles ?? [],
    ...(hotkeySource ? { hotkeySource } : {}),
  };
  validateSourcePatchDirectives(directives);
  return {
    provider,
    packagePath,
    manifest,
    rawSources: ownedRawSources,
    ...(ownedRawHotkeySource ? { rawHotkeySource: ownedRawHotkeySource } : {}),
    bundle,
    directives,
    ...(scanReceipt ? { scanReceipt } : {}),
    ...(scanInventory ? { scanInventory } : {}),
  };
}

function materializeSourceOverlay(
  prepared: PreparedExtension,
): SourceOverlay {
  const sources = prepared.bundle.hotkeySource
    ? [...prepared.bundle.sources, prepared.bundle.hotkeySource]
    : prepared.bundle.sources;
  return applyOwnedSourcePatches(sources, prepared.directives.map(directive => ({ id: prepared.manifest.id, directive })));
}

export function applyExtension(
  project: ProgramBundle,
  extension: LoadedExtension,
): ProgramBundle {
  return applyExtensions(project, [extension]);
}

export function applyExtensionSources(
  project: ProgramBundle,
  extension: LoadedExtension,
  rawSources: readonly ProgramSource[],
  rawHotkeySource = extension.rawHotkeySource,
): ProgramBundle {
  return applyExtensionsSources(project, [extension], [rawSources], [rawHotkeySource]);
}

export function applyExtensions(
  project: ProgramBundle,
  extensions: readonly LoadedExtension[],
  report?: ExtensionReport,
): ProgramBundle {
  return applyExtensionsSources(
    project,
    extensions,
    extensions.map((extension) => extension.rawSources),
    extensions.map((extension) => extension.rawHotkeySource),
    report,
  );
}

export function applyExtensionsSources(
  project: ProgramBundle,
  extensions: readonly LoadedExtension[],
  rawSources: readonly (readonly ProgramSource[])[],
  rawHotkeySources: readonly (ProgramSource | undefined)[] = [],
  report?: ExtensionReport,
): ProgramBundle {
  if (rawSources.length !== extensions.length) {
    throw new Error("extension source layer count does not match extensions");
  }
  if (rawHotkeySources.length > extensions.length) {
    throw new Error("extension hotkey layer count does not match extensions");
  }
  const ordered = orderExtensionLayers(extensions, rawSources, rawHotkeySources);
  const ranks = extensionRuntimeLayerMap(project, ordered.map(({ extension }) => extension));
  const allSources = [
    ...project.sources.map((source) => ({ source, layer: ranks.project(source.layer) })),
    ...ordered.flatMap(({ sources }, index) =>
      sources.map((source) => ({ source, layer: ranks.extension(index) }))),
  ];
  const allDataFiles = [
    ...(project.dataFiles ?? []).map((file) => ({ ...file, layer: ranks.project(file.layer ?? 0) })),
    ...ordered.flatMap(({ extension }, index) =>
      (extension.bundle.dataFiles ?? []).map((file) => ({ ...file, layer: ranks.extension(index) }))),
  ];
  const extensionSources = new Set(ordered.flatMap(({ sources, hotkey }) => hotkey ? [...sources, hotkey] : sources));
  const needsMacros = [...extensionSources].some(({ text }) =>
    text.includes("[[") || /\[[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]*(?:(?:IF|ELSEIF)[{\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]|\{)/im.test(text));
  const context = sourcePatchContext(
    allSources, allDataFiles, project.debugMode ?? false, project.renames, project.projectConfig, extensionSources, needsMacros,
  );
  const rebuilt = ordered.map(
    ({ extension, sources, hotkey }) =>
      buildPreparedExtension(
        extension.provider,
        extension.manifest,
        extension.bundle.profile,
        sources,
        hotkey,
        extension.bundle.dataFiles,
        extension.packagePath,
        extension.scanReceipt,
        extension.scanInventory,
        context,
      ),
  );
  const sources = [
    ...project.sources.map((source) => ({
      ...source,
      layer: ranks.project(source.layer),
    })),
    ...rebuilt.flatMap((extension, index) =>
      extension.bundle.sources.map((source) => ({
        ...source,
        layer: ranks.extension(index),
      }))),
  ];
  const projectHotkey = project.hotkeySource
    ? { ...project.hotkeySource, layer: ranks.project(project.hotkeySource.layer) }
    : undefined;
  const hotkeySource = rebuilt.reduce(
    (active, extension, index) => selectHotkey(
      active,
      extension.bundle.hotkeySource
        ? { ...extension.bundle.hotkeySource, layer: ranks.extension(index) }
        : undefined,
    ),
    projectHotkey,
  );
  const directives = rebuilt.flatMap(extension =>
    extension.directives.map(directive => ({ id: extension.manifest.id, directive })),
  );
  const patched = applyOwnedSourcePatches(
    hotkeySource ? [...sources, hotkeySource] : sources,
    directives,
    report ?? { patches: [], warnings: [] },
  );
  if (report) {
    const seenPaths = new Map<string, string>();
    const seenFunctions = new Map<string, string>();
    const seenWarnings = new Set<string>();
    const warn = (message: string) => {
      if (!seenWarnings.has(message)) {
        seenWarnings.add(message);
        report.warnings.push(message);
      }
    };
    const consider = (name: string, owner: string, table: Map<string, string>, kind: string) => {
      const key = name.toLowerCase();
      const previous = table.get(key);
      if (previous && previous !== owner) warn(`${kind} ${name} is present in both ${previous} and ${owner}.`);
      table.set(key, owner);
    };
    const owners = [
      ...project.sources.map(() => "project"),
      ...rebuilt.flatMap(extension => extension.bundle.sources.map(() => `extension "${extension.manifest.id}"`)),
    ];
    const ownedSources = patched.memory.slice(0, sources.length).map((source, index) => ({
      source,
      owner: owners[index] ?? "project",
    }));
    for (const { source, owner } of ownedSources) {
      consider(source.path, owner, seenPaths, "Source");
      if (!/\.erb$/iu.test(source.path)) continue;
      for (const [, name] of source.text.matchAll(/^[ \t]*@([\p{L}\p{N}_]+)(?=[\s(\r\n]|$)/gmu)) {
        if (name && !/^EVENT/iu.test(name)) consider(name, owner, seenFunctions, "Function");
      }
    }
    const dataPaths = new Map<string, string>();
    for (const file of project.dataFiles ?? []) consider(file.path, "project", dataPaths, "Data");
    for (const { extension } of ordered) for (const file of extension.bundle.dataFiles ?? []) {
      consider(file.path, `extension "${extension.manifest.id}"`, dataPaths, "Data");
    }
  }
  const hotkeyIndex = sources.length;
  const { profile, sources: _sources, dataFiles: _dataFiles, hotkeySource: _hotkeySource, ...metadata } = project;
  return {
    profile,
    sources: patched.memory.slice(0, hotkeyIndex),
    dataFiles: mergeDataFiles(project.dataFiles ?? [], rebuilt, ranks),
    ...(hotkeySource ? { hotkeySource: patched.memory[hotkeyIndex]! } : {}),
    ...metadata,
  };
}

function mergeDataFiles(
  project: readonly ProjectDataFile[],
  extensions: readonly Pick<PreparedExtension, "bundle">[],
  ranks: ExtensionRuntimeLayerMap,
): ProjectDataFile[] {
  return [
    ...project.map((file) => ({ ...file, layer: ranks.project(file.layer ?? 0) })),
    ...extensions.flatMap((extension, index) =>
      (extension.bundle.dataFiles ?? []).map((file) => ({
        ...file,
        layer: ranks.extension(index),
      })),
    ),
  ]
    .map((file, index) => ({ file, index }))
    .sort(
      (left, right) => left.file.layer - right.file.layer || left.index - right.index,
    )
    .map(({ file }) => file);
}

export interface ExtensionRuntimeLayerMap {
  project(layer: number): number;
  extension(index: number): number;
}

export function extensionRuntimeLayerMap(
  project: ProgramBundle,
  extensions: readonly Pick<LoadedExtension, "manifest">[],
): ExtensionRuntimeLayerMap {
  const projectLayers = new Set([
    ...project.sources.map(({ layer }) => layer),
    ...(project.hotkeySource ? [project.hotkeySource.layer] : []),
    ...(project.dataFiles ?? []).map(({ layer }) => layer ?? 0),
  ]);
  const keys = [
    ...[...projectLayers].map((priority) => ({ priority, order: -1 })),
    ...extensions.map((extension, order) => ({
      priority: extension.manifest.priority,
      order,
    })),
  ].sort((left, right) => left.priority - right.priority || left.order - right.order);
  if (new Set(keys.map(({ priority }) => priority)).size === keys.length) {
    return {
      project: (priority) => priority,
      extension: (index) => extensions[index]!.manifest.priority,
    };
  }
  const ranks = new Map(keys.map((key, rank) => [`${key.priority}\0${key.order}`, rank]));
  const rank = (priority: number, order: number) => {
    const value = ranks.get(`${priority}\0${order}`);
    if (value === undefined) throw new Error("extension runtime layer is unavailable");
    return value;
  };
  return {
    project: (priority) => rank(priority, -1),
    extension: (index) => rank(extensions[index]!.manifest.priority, index),
  };
}

function orderExtensions(
  extensions: readonly LoadedExtension[],
): LoadedExtension[] {
  return [...extensions].sort(compareExtensions);
}

function orderExtensionLayers(
  extensions: readonly LoadedExtension[],
  sources: readonly (readonly ProgramSource[])[],
  hotkeys: readonly (ProgramSource | undefined)[],
): Array<{
  extension: LoadedExtension;
  sources: readonly ProgramSource[];
  hotkey: ProgramSource | undefined;
}> {
  return extensions
    .map((extension, index) => ({
      extension,
      sources: sources[index] ?? extension.rawSources,
      hotkey: hotkeys[index] ?? extension.rawHotkeySource,
    }))
    .sort((left, right) => compareExtensions(left.extension, right.extension));
}

type PackageOrder = Pick<LoadedExtension, "manifest" | "packagePath">;

export function compareExtensions(left: PackageOrder, right: PackageOrder): number {
  return left.manifest.priority - right.manifest.priority || comparePackageNames(left, right);
}

export function comparePackageNames(left: PackageOrder, right: PackageOrder): number {
  return compareUtf8(left.manifest.id, right.manifest.id) || compareUtf8(left.packagePath, right.packagePath);
}

export function selectHotkey(
  project: ProgramSource | undefined,
  extension: ProgramSource | undefined,
): ProgramSource | undefined {
  if (!extension || (project && extension.layer < project.layer)) return project;
  return extension;
}

function decodeManifest(bytes: Uint8Array): string {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new Error("extension manifest must be valid UTF-8");
  }
}

function isRootHotkey(path: string): boolean {
  return path.toLowerCase() === "hotkey.erb";
}
