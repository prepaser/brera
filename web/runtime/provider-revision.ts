import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";
import type { ProviderScanReceipt } from "./provider-types.js";

// Immutable ZIP resources carry the archive and entry identity through overlays.
export const archiveResourceDigests = new WeakMap<Uint8Array, string>();

export function sourceReceiptEntries(receipt: ProviderScanReceipt): string[] {
  const files = (receipt.files ?? []).map(({ path, digest }) => `${path}\0${digest}`);
  if (receipt.kind === "artifact") files.push(`${receipt.origin ?? ""}\0${receipt.scope ?? ""}\0${receipt.path}\0${receipt.contentDigest ?? receipt.digest}`);
  return files.toSorted();
}

export async function mapProviderTasks<T, R>(
  values: readonly T[],
  concurrency: number,
  signal: AbortSignal | undefined,
  task: (value: T, signal?: AbortSignal) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(values.length);
  let next = 0;
  let failed = false;
  let firstError: unknown;
  const owner = new AbortController();
  const linked = linkAbortSignals(owner.signal, signal);
  const worker = async (): Promise<void> => {
    try {
      while (true) {
        if (failed) return;
        linked.signal.throwIfAborted();
        const index = next++;
        if (index >= values.length) return;
        results[index] = await abortableHostWait(task(values[index]!, linked.signal), linked.signal);
      }
    } catch (error) {
      if (!failed) {
        failed = true;
        firstError = error;
        owner.abort(error);
      }
      throw error;
    }
  };
  const workers = Math.min(Math.max(1, concurrency), Math.max(1, values.length));
  try {
    await Promise.all(Array.from({ length: workers }, () => worker()));
  } catch {
    throw firstError;
  } finally {
    linked.cleanup();
  }
  return results;
}
