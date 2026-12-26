import type { EditorSourceWorkspace } from "./editor.js";
import type { SourceWriteReceipt } from "./editor-source-types.js";
import {
  assertExtensionTargets,
  discoverEnabledManifests,
  extensionCollectionEntries,
  gameExtensionRoot,
  loadExtensionSources,
  manifestsOf,
  type ExtensionSource,
  type LoadedExtensionSelection,
} from "./extension.js";
import type { ExtensionReport } from "./extension-report.js";
import { sourceWorkspace } from "./extension-runtime.js";
import { runtimeProjectFingerprint, runtimeProjectFingerprintWithInventory } from "./project-fingerprint.js";
import { scanProviderBundleSnapshot, type ProjectScanOptions, type ProjectScanResult } from "./project-scan.js";
import { encodePacket, type ProgramBundle } from "./protocol.js";
import {
  captureProjectRevision,
  captureProviderFileRevision,
  providerResourceInventory,
  providerResourceRevision,
  providerSourceReceiptMatches,
  type FileProvider,
  type ProviderRequestOptions,
  type ProviderScanReceipt,
  type ResourceInventory,
} from "./provider.js";
import { digest } from "./replay.js";
import { abortableHostWait as abortable } from "./runtime-helpers.js";
import type { RevisionOptions } from "./scan-status.js";

const HOT_RELOAD_STABLE_BUILD_ATTEMPTS = 3;

interface ScannedProject {
  project: ProgramBundle;
  extension: LoadedExtensionSelection | null;
  scanReceipt: ProviderScanReceipt;
  scanInventory: string;
  resources: string;
}

interface ReloadBuild extends ScannedProject {
  report: ExtensionReport;
  bundle: ProgramBundle;
  workspace: EditorSourceWorkspace;
}

interface VerifiedBuild {
  build: ReloadBuild;
  revision: ReloadRevision;
}

interface WatchEnvironment {
  isDesktop(provider: FileProvider): boolean;
  debugMode(): boolean;
  activeFingerprint(): string | undefined;
}

export interface ReloadRevision {
  readonly source: string;
  readonly resources: string;
  readonly inventory: string;
  readonly receipts: readonly ProviderScanReceipt[];
  readonly manifests: readonly ProviderScanReceipt[];
  readonly projectResources: ResourceInventory;
  readonly extensionResources: ResourceInventory[];
}

export interface ReloadWatch {
  revision(options?: RevisionOptions, candidate?: ReloadBuild, localResourceMaxAgeMs?: number): Promise<ReloadRevision>;
  initialBuild(resources: string, baseline: ReloadRevision, signal: AbortSignal): Promise<VerifiedBuild | null>;
  rebuild(current: () => boolean, options: ProjectScanOptions, verification: () => RevisionOptions): Promise<VerifiedBuild | null>;
  accept(build: ReloadBuild, revision: ReloadRevision): void;
  acceptResources(revision: ReloadRevision): void;
  writtenRevision(before: ReloadRevision, write: SourceWriteReceipt, signal?: AbortSignal): Promise<ReloadRevision | null>;
  resourcesChanged(revision: ReloadRevision): boolean;
  setFingerprintProvider(provider: FileProvider): void;
  invalidateFingerprint(): void;
  resourceInventory(fingerprint: string): ResourceInventory;
  captureResources(revision: ReloadRevision, options?: ProviderRequestOptions): Promise<ResourceInventory>;
  fingerprint(bundle: ProgramBundle, options?: ProviderRequestOptions, inventory?: ResourceInventory): Promise<string>;
  verifyFingerprint(bundle: ProgramBundle, options?: ProviderRequestOptions): Promise<string>;
  selectedExtension(): LoadedExtensionSelection | null;
}

export class ExtensionSelectionChangedError extends Error {
  constructor(message = "extension package membership changed; reselect the project") {
    super(message);
    this.name = "ExtensionSelectionChangedError";
  }
}

export function createReloadWatch(
  provider: FileProvider,
  { bundle: initialProject, receipt: initialReceipt, inventory: initialInventory }: ProjectScanResult,
  initialExtension: LoadedExtensionSelection | null,
  projectName: string,
  sources: readonly ExtensionSource[],
  env: WatchEnvironment,
): ReloadWatch {
  let project = initialProject;
  let projectReceipt = initialReceipt;
  let loadedExtension = initialExtension;
  let acceptedResources: string | null = null;
  let fingerprintProvider = provider;
  const fingerprintInventories = new Map<string, ResourceInventory>();
  const localResourceChecks = new WeakMap<FileProvider, { inventory: ResourceInventory; checkedAt: number }>();
  const desktopResources = new WeakSet<FileProvider>();
  if (env.isDesktop(provider)) desktopResources.add(provider);
  const readResources = async (resourceProvider: FileProvider, options: ProviderRequestOptions, maxAgeMs: number) => {
    if (resourceProvider.kind !== "local" && !desktopResources.has(resourceProvider)) return providerResourceInventory(resourceProvider, options);
    const checkedAt = performance.now();
    const previous = localResourceChecks.get(resourceProvider);
    if (previous && checkedAt - previous.checkedAt < maxAgeMs) return previous.inventory;
    const inventory = await providerResourceInventory(resourceProvider, options);
    options.signal?.throwIfAborted();
    localResourceChecks.set(resourceProvider, { inventory, checkedAt });
    return inventory;
  };
  const revision = async (options: RevisionOptions = {}, candidate?: ReloadBuild, localResourceMaxAgeMs = 0) => {
    const selectedProject = candidate?.project ?? project;
    const selectedExtension = candidate ? candidate.extension : loadedExtension;
    options.signal?.throwIfAborted();
    provider.invalidate?.();
    for (const source of selectedExtension?.sources ?? []) source.root.invalidate?.();
    for (const extension of selectedExtension?.extensions ?? []) {
      extension.provider.invalidate?.();
    }
    if (acceptedResources !== null || candidate !== undefined) {
      const root = await gameExtensionRoot(provider, options.signal);
      if (root?.identity !== sources.find(source => source.automatic)?.root.identity) {
        throw new ExtensionSelectionChangedError();
      }
      if (!selectedExtension && sources.length && (await discoverEnabledManifests(sources, options.signal ? { signal: options.signal } : {})).length) {
        throw new ExtensionSelectionChangedError();
      }
    }
    const projectPaths = bundlePaths(selectedProject, candidate?.scanReceipt ?? projectReceipt);
    const { source: projectSource, inventory: projectInventory } = await captureProjectRevision(
      provider, projectPaths, options, options.onPhase,
    );
    const values = [projectSource.revision];
    const receipts = [projectSource.receipt];
    const manifests: ProviderScanReceipt[] = [];
    const inventories = [projectInventory];
    options.onPhase?.("resources");
    const projectResources = await readResources(provider, options, localResourceMaxAgeMs);
    const resources = [projectResources.revision];
    const extensionResources: ResourceInventory[] = [];
    if (selectedExtension) {
      options.onPhase?.("extensions");
      for (const source of selectedExtension.sources) {
        if (source.automatic ? desktopResources.has(provider) : env.isDesktop(source.root)) {
          for (const extension of source.extensions) desktopResources.add(extension.provider);
        }
        const manifestPaths = source.automatic ? [] : ["extension.json"];
        if (source.collection) {
          const members = extensionCollectionEntries(await abortable(
            source.root.list("", options.signal, options.onProgress), options.signal,
          )).map(entry => entry.path);
          inventories.push(await digest(encodePacket(members)));
          manifestPaths.push(...members.map(path => path + "/extension.json"));
        }
        const snapshot = await captureProviderFileRevision(source.root, manifestPaths, options);
        manifests.push(snapshot.receipt);
        values.push(snapshot.revision);
      }
      for (const extension of selectedExtension.extensions) {
        const extensionPaths = bundlePaths(extension.bundle, extension.scanReceipt);
        const { source, inventory: extensionInventory } = await captureProjectRevision(extension.provider, extensionPaths, options);
        values.push(source.revision);
        receipts.push(source.receipt);
        inventories.push(extensionInventory);
        const inventory = await readResources(extension.provider, options, localResourceMaxAgeMs);
        extensionResources.push(inventory);
        resources.push(inventory.revision);
      }
    }
    return {
      source: await digest(encodePacket(values)),
      resources: await digest(encodePacket(resources)),
      inventory: await digest(encodePacket(inventories)),
      receipts,
      manifests,
      projectResources,
      extensionResources,
    };
  };
  const buildWorkspace = async (scan: ScannedProject, signal?: AbortSignal): Promise<ReloadBuild> => {
    const workspace = await sourceWorkspace(provider, scan.project, scan.extension, env.debugMode(), signal);
    return { ...scan, ...workspace };
  };
  return {
    revision,
    async initialBuild(resources, baseline, signal) {
      const scan = {
        project,
        extension: loadedExtension,
        scanReceipt: projectReceipt,
        scanInventory: await scanInventoryFingerprint(initialInventory, loadedExtension),
        resources,
      };
      if (!reloadBuildCurrent(scan, baseline)) return null;
      return { build: await buildWorkspace(scan, signal), revision: baseline };
    },
    async rebuild(current, options, verification) {
      options.signal?.throwIfAborted();
      provider.invalidate?.();
      for (const source of loadedExtension?.sources ?? []) source.root.invalidate?.();
      for (const extension of loadedExtension?.extensions ?? []) {
        extension.provider.invalidate?.();
      }
      const resourceOptions = options.signal ? { signal: options.signal } : {};
      const resources = await resourceRevisionForSelection(provider, loadedExtension, resourceOptions);
      const scanned = await scanProviderBundleSnapshot(provider, options);
      const nextProject = scanned.bundle;
      const nextExtension = loadedExtension
        ? await loadExtensionSources(loadedExtension.sources, options)
        : null;
      if (nextExtension?.signature !== loadedExtension?.signature) {
        throw new ExtensionSelectionChangedError();
      }
      if (nextExtension) assertExtensionTargets(manifestsOf(nextExtension), nextProject, projectName);
      const build = await buildWorkspace({
        project: nextProject,
        extension: nextExtension,
        scanReceipt: scanned.receipt,
        scanInventory: await scanInventoryFingerprint(scanned.inventory, nextExtension),
        resources,
      }, options.signal);
      let accepted = false;
      try {
        if (!current()) return null;
        const verified = await abortable(revision(verification(), build), options.signal);
        accepted = current() && reloadBuildCurrent(build, verified);
        return accepted ? { build, revision: verified } : null;
      } finally {
        if (!accepted) await closeSourceWorkspace(build.workspace);
      }
    },
    accept(build, accepted) {
      project = build.project;
      projectReceipt = build.scanReceipt;
      loadedExtension = build.extension;
      acceptedResources = accepted.resources;
    },
    acceptResources(accepted) {
      acceptedResources = accepted.resources;
    },
    async writtenRevision(before, write, signal) {
      const providers = [provider, ...(loadedExtension?.extensions ?? []).map(extension => extension.provider)];
      const owner = providers.indexOf(write.provider);
      if (owner < 0 || !before.receipts[owner]?.files?.some(file => file.path === write.path)) return null;
      const expected = before.receipts.map((receipt, index) => index !== owner ? receipt : {
        ...receipt,
        files: receipt.files!.map(file => file.path === write.path ? { ...file, digest: write.digest } : file),
      });
      const after = await revision(signal ? { signal } : {});
      if (after.inventory !== before.inventory || after.resources !== before.resources ||
        after.receipts.length !== expected.length ||
        !expected.every((receipt, index) => providerSourceReceiptMatches(receipt, after.receipts[index]!)) ||
        before.manifests.length !== after.manifests.length ||
        !before.manifests.every((receipt, index) => providerSourceReceiptMatches(receipt, after.manifests[index]!))) return null;
      return after;
    },
    resourcesChanged(next) {
      return acceptedResources !== null && acceptedResources !== next.resources;
    },
    setFingerprintProvider(next) {
      fingerprintProvider = next;
    },
    invalidateFingerprint() {
      fingerprintProvider.invalidate?.();
    },
    resourceInventory(fingerprint) {
      const inventory = fingerprintInventories.get(fingerprint);
      if (!inventory) throw new Error("Project resource snapshot is unavailable; reload before replaying.");
      return inventory;
    },
    async captureResources(revision, options) {
      if (!loadedExtension && fingerprintProvider === provider) return revision.projectResources;
      fingerprintProvider.invalidate?.();
      return providerResourceInventory(fingerprintProvider, options);
    },
    async fingerprint(bundle, options, inventory) {
      const result = await runtimeProjectFingerprintWithInventory(bundle, fingerprintProvider, loadedExtension, options, inventory);
      fingerprintInventories.delete(result.fingerprint);
      fingerprintInventories.set(result.fingerprint, result.inventory);
      const active = env.activeFingerprint();
      while (fingerprintInventories.size > 4) {
        const stale = [...fingerprintInventories.keys()].find((key) => key !== active && key !== result.fingerprint);
        if (stale === undefined) break;
        fingerprintInventories.delete(stale);
      }
      return result.fingerprint;
    },
    verifyFingerprint(bundle, options) {
      fingerprintProvider.invalidate?.();
      return runtimeProjectFingerprint(bundle, fingerprintProvider, loadedExtension, options);
    },
    selectedExtension() {
      return loadedExtension;
    },
  };
}

export function sameReloadRevision(left: ReloadRevision, right: ReloadRevision): boolean {
  return left.source === right.source &&
    left.resources === right.resources &&
    left.inventory === right.inventory;
}

export async function rebuildStable(
  watch: ReloadWatch,
  current: () => boolean,
  signal: AbortSignal,
  localSources?: ProjectScanOptions["localSources"],
): Promise<VerifiedBuild | null> {
  const options = { signal, ...(localSources && { localSources }) };
  for (let attempt = 0; attempt < HOT_RELOAD_STABLE_BUILD_ATTEMPTS; attempt += 1) {
    const result = await watch.rebuild(current, options, () => options);
    if (result || !current()) return result;
  }
  throw new Error("files kept changing during hot reload; retrying");
}

function reloadBuildCurrent(scan: ScannedProject, revision: ReloadRevision): boolean {
  if (scan.scanInventory !== revision.inventory || scan.resources !== revision.resources) return false;
  const [project, ...packages] = revision.receipts;
  if (!project || !providerSourceReceiptMatches(scan.scanReceipt, project)) return false;
  const extensions = scan.extension?.extensions ?? [];
  const sources = scan.extension?.sources ?? [];
  return packages.length === extensions.length && revision.manifests.length === sources.length &&
    extensions.every((extension, index) => extension.scanReceipt && providerSourceReceiptMatches(extension.scanReceipt, packages[index]!)) &&
    sources.every((source, index) => providerSourceReceiptMatches(source.scanManifests, revision.manifests[index]!));
}

export async function closeSourceWorkspace(workspace: EditorSourceWorkspace | null): Promise<void> {
  try { await workspace?.rawReader?.close(); } catch (error) { console.warn("source cache cleanup failed", error); }
}

function bundlePaths(bundle: ProgramBundle, receipt?: ProviderScanReceipt): string[] {
  if (receipt?.files) return receipt.files.map(({ path }) => path);
  return [
    ...bundle.sources.map(({ path }) => path),
    ...(bundle.hotkeySource ? [bundle.hotkeySource.path] : []),
    ...(bundle.dataFiles ?? []).map(({ path }) => path),
  ];
}

async function scanInventoryFingerprint(
  project: string,
  selection: LoadedExtensionSelection | null,
): Promise<string> {
  const values = [project];
  for (const source of selection?.sources ?? []) {
    if (source.collection) values.push(await digest(encodePacket(source.scanMembers)));
  }
  for (const extension of selection?.extensions ?? []) values.push(extension.scanInventory ?? "");
  return digest(encodePacket(values));
}

export async function resourceRevisionForSelection(
  provider: FileProvider,
  selection: LoadedExtensionSelection | null,
  options: ProviderRequestOptions,
  baseResources?: string,
): Promise<string> {
  const resources = [baseResources ?? await providerResourceRevision(provider, options)];
  for (const extension of selection?.extensions ?? []) {
    resources.push(await providerResourceRevision(extension.provider, options));
  }
  return digest(encodePacket(resources));
}
