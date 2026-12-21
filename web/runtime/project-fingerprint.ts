import type { LoadedExtensionSelection } from "./extension.js";
import type { ProgramBundle } from "./protocol.js";
import { isResourceFile, projectResourceOverlayInventory, providerResourceInventory, verifyProviderResourceInventory, type FileProvider, type ProviderRequestOptions, type ResourceInventory } from "./provider.js";
import type { MemoryWriteOverlay } from "./project-types.js";
import { projectFingerprint } from "./replay.js";
import { replayProjectIdentity } from "./replay-projection.js";

export class ReplayResourceMismatchError extends Error {
  constructor() {
    super("Project resources changed; reload before recording or replaying.");
  }
}

export function runtimeResourceFingerprint(
  bundle: ProgramBundle,
  selection: LoadedExtensionSelection | null,
  inventory: ResourceInventory,
  signal?: AbortSignal,
): Promise<string> {
  return projectFingerprint(replayProjectIdentity(bundle, inventory.revision, extensionIdentity(selection)), signal);
}

export async function runtimeProjectFingerprint(
  bundle: ProgramBundle,
  provider: FileProvider,
  selection: LoadedExtensionSelection | null,
  options: ProviderRequestOptions = {},
): Promise<string> {
  return (await runtimeProjectFingerprintWithInventory(bundle, provider, selection, options)).fingerprint;
}

export async function runtimeProjectFingerprintWithInventory(
  bundle: ProgramBundle,
  provider: FileProvider,
  selection: LoadedExtensionSelection | null,
  options: ProviderRequestOptions = {},
  verifiedInventory?: ResourceInventory,
): Promise<{ readonly fingerprint: string; readonly inventory: ResourceInventory }> {
  options.signal?.throwIfAborted();
  const inventory = verifiedInventory ?? await providerResourceInventory(provider, options);
  const fingerprint = await runtimeResourceFingerprint(bundle, selection, inventory, options.signal);
  return { fingerprint, inventory };
}

export async function runtimeReplayProjectFingerprint(
  bundle: ProgramBundle,
  provider: FileProvider,
  selection: LoadedExtensionSelection | null,
  overlay: MemoryWriteOverlay,
  options: ProviderRequestOptions = {},
  baseline?: ResourceInventory,
  loadedFingerprint?: string,
): Promise<{ fingerprint: string; current: () => boolean }> {
  const current = observeReplayOverlay(overlay);
  const checked = baseline
    ? await verifyProviderResourceInventory(provider, baseline, overlay, options)
    : { inventory: await providerResourceInventory(provider, options, overlay), matches: true };
  if (!checked.matches) throw new ReplayResourceMismatchError();
  const resources = checked.inventory.revision;
  const fingerprint = loadedFingerprint && baseline?.revision === resources
    ? loadedFingerprint
    : await runtimeResourceFingerprint(bundle, selection, checked.inventory, options.signal);
  if (!current()) throw new Error("Memory-only resources changed while preparing the replay.");
  return { fingerprint, current };
}

export async function projectedReplayProjectFingerprint(
  bundle: ProgramBundle,
  selection: LoadedExtensionSelection | null,
  baseline: ResourceInventory,
  overlay: MemoryWriteOverlay,
  signal?: AbortSignal,
): Promise<{ fingerprint: string; current: () => boolean }> {
  const current = observeReplayOverlay(overlay);
  const inventory = await projectResourceOverlayInventory(baseline, overlay, signal);
  const fingerprint = await runtimeResourceFingerprint(bundle, selection, inventory, signal);
  return { fingerprint, current };
}

function observeReplayOverlay(overlay: MemoryWriteOverlay): () => boolean {
  const resourcePath = (path: string) => ["resources", "sound", "font"].includes(path.toLowerCase()) || isResourceFile(path);
  const files = new Map([...overlay.files].filter(([, file]) => resourcePath(file.path)));
  const deleted = new Set([...overlay.deleted].filter(resourcePath));
  return () => {
    let count = 0;
    for (const [key, file] of overlay.files) {
      if (!resourcePath(file.path)) continue;
      if (files.get(key) !== file) return false;
      count += 1;
    }
    if (count !== files.size) return false;
    count = 0;
    for (const path of overlay.deleted) {
      if (!resourcePath(path)) continue;
      if (!deleted.has(path)) return false;
      count += 1;
    }
    return count === deleted.size;
  };
}

function extensionIdentity(selection: LoadedExtensionSelection | null) {
  return (selection?.extensions ?? []).map(({ manifest, packagePath }) => ({
    id: manifest.id,
    priority: manifest.priority,
    packagePath,
  }));
}
