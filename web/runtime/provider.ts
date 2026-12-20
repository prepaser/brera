import { HttpFileProvider, directoryUrl } from "./provider-http.js";
import { LocalFileProvider } from "./provider-local.js";
import { WebDavFileProvider } from "./provider-webdav.js";
import { OverlayFileProvider } from "./provider-overlay.js";
import { ScopedFileProvider } from "./provider-scoped.js";
import type { FileProvider } from "./provider-types.js";
import { abortableHostWait } from "./runtime-helpers.js";

export type {
  FileProvider,
  ProviderCapabilities,
  ProviderEntry,
  ProviderFile,
  ProviderFileRead,
  ProviderRequestOptions,
  ProviderProgressObserver,
  ProviderKind,
  ProviderScanFileReceipt,
  ProviderScanReceipt,
  ProviderSourceRevision,
  ProviderWriteRead,
} from "./provider-types.js";
export type { ResourceInventory, ResourceMemoryOverlay } from "./provider-internals.js";

export {
  LocalFileProvider,
  WebDavFileProvider,
  OverlayFileProvider,
  HttpFileProvider,
  ScopedFileProvider,
};

export {
  persistentProviderIdentity,
  persistentProviderIdentities,
  providerPhysicalLockIdentity,
  withProviderWriteLock,
} from "./provider-locks.js";
export { normalizePath, resolveRelativePath } from "./provider-paths.js";

export {
  MAX_RESOURCE_BYTES,
  captureProviderSourceRevision,
  captureProjectRevision,
  captureProviderFileRevision,
  providerSourceRevision,
  providerSourceReceiptMatches,
  verifyProviderScanReceipt,
  providerInventoryRevision,
  providerResourceRevision,
  providerResourceInventory,
  replayResourceInventoriesMatch,
  projectResourceOverlayInventory,
  verifyProviderResourceInventory,
  isResourceFile,
  hasSkippedResourceSegment,
} from "./provider-internals.js";

export async function createUrlProvider(root: string | URL, identity?: string, signal?: AbortSignal): Promise<FileProvider> {
  signal?.throwIfAborted();
  const url = directoryUrl(root);
  const controller = new AbortController();
  const cancel = () => controller.abort(signal?.reason);
  signal?.addEventListener("abort", cancel, { once: true });
  const timer = setTimeout(() => controller.abort(new DOMException("Source detection timed out; retry the connection", "TimeoutError")), 30_000);
  let response: Response | null;
  try {
    response = await abortableHostWait(fetch(url, {
      method: "PROPFIND",
      headers: { Depth: "0" },
      signal: controller.signal,
    }), controller.signal).catch(error => {
      controller.signal.throwIfAborted();
      if (!(error instanceof TypeError)) throw error;
      return null;
    });
    signal?.throwIfAborted();
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", cancel);
  }
  void response?.body?.cancel().catch(() => undefined);
  if (response?.ok) return new WebDavFileProvider(url, identity);
  if (response && response.status !== 405 && response.status !== 501) {
    throw new Error(`WebDAV probe ${response.status} for ${url}`);
  }
  return new HttpFileProvider(url, identity);
}
