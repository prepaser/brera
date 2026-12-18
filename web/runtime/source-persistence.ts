import type { EditorSourceTarget } from "./editor.js";
import type { FileProvider } from "./provider.js";
import type { ProgramSource } from "./protocol.js";
import type { SourceWriteReceipt } from "./editor-source-types.js";
import { digestBytes } from "./provider-http.js";
import { decodeProjectText, encodeEditedText } from "./text-codec.js";
import { selectCaseInsensitiveEntry } from "./provider-path-resolution.js";
import { abortableHostWait } from "./runtime-helpers.js";
import { ConditionalWriteUnsupportedError, isWriteUncertain } from "./provider-types.js";

const sourceMutationTails = new WeakMap<FileProvider, Map<string, Promise<void>>>();
const SOURCE_OPERATION_TIMEOUT_MS = 30_000;
type RetainSourceMutation = (operation: Promise<unknown>) => void;

function sourceDeadline(signal: AbortSignal | undefined, message: string) {
  const controller = new AbortController();
  const abort = () => controller.abort(signal?.reason);
  const timeout = setTimeout(() => controller.abort(new DOMException(message, "TimeoutError")), SOURCE_OPERATION_TIMEOUT_MS);
  let cancelled: ReturnType<typeof setTimeout> | undefined;
  if (signal?.aborted) cancelled = setTimeout(abort, 0);
  else signal?.addEventListener("abort", abort, { once: true });
  return {
    signal: controller.signal,
    cleanup() {
      clearTimeout(timeout);
      if (cancelled !== undefined) clearTimeout(cancelled);
      signal?.removeEventListener("abort", abort);
    },
  };
}

export class SourceWriteUncertainError extends Error {
  constructor(path: string, cause: unknown) {
    const detail = cause instanceof Error ? cause.message : String(cause);
    super(`Source write for ${path} may have committed, but verification failed: ${detail}. Retry save or reload the source.`, { cause });
    this.name = "SourceWriteUncertainError";
  }
}

function uncertainRollback(path: string, errors: unknown[]): AggregateError {
  const error = new AggregateError(errors, `failed to save and restore ${path}; write verification failed and the source may have changed. Retry save or reload the source.`);
  error.name = "SourceWriteUncertainError";
  return error;
}

export function sourceTarget(
  provider: FileProvider,
  source: ProgramSource,
  label: string,
): EditorSourceTarget {
  let expected = normalize(source.text);
  let resolvedPath = source.path;
  let lastWrite: SourceWriteReceipt | null = null;
  let pending: { readonly data: Uint8Array; readonly text: string; readonly path: string } | null = null;
  let recovery: {
    readonly original: Uint8Array;
    readonly written: Uint8Array;
    readonly path: string;
    restored: boolean;
    reconcile: boolean;
  } | null = null;
  const releasePending = () => {
    if (pending) provider.releaseFileWriteOwnership?.(pending.path, pending.data);
    pending = null;
  };
  const recover = async (signal: AbortSignal | undefined, retain: RetainSourceMutation): Promise<void> => {
    signal?.throwIfAborted();
    if (!recovery) return;
    const current = recovery;
    const deadline = sourceDeadline(signal, "Source rollback timed out");
    try {
      if (!current.restored && current.reconcile) {
        const stored = await abortableHostWait(provider.readFile(current.path, deadline.signal), deadline.signal);
        if (stored && equalBytes(stored, current.original)) current.restored = true;
      }
      if (!current.restored) {
        if (!provider.restoreFileIfOwned) {
          recovery = null;
          throw new Error(`write verification failed for ${source.path}`);
        }
        const attempt = Promise.resolve().then(() => provider.restoreFileIfOwned!(
          current.path,
          current.original,
          current.written,
          deadline.signal,
        )).then((restored) => {
          if (restored) current.restored = true;
          return restored;
        });
        retain(attempt);
        let restored: boolean;
        try {
          restored = await abortableHostWait(attempt, deadline.signal);
        } catch (error) {
          current.reconcile = true;
          throw error;
        }
        if (!restored) {
          recovery = null;
          throw new Error(`write verification failed for ${source.path}`);
        }
      }
      const restored = await abortableHostWait(provider.readFile(current.path, deadline.signal), deadline.signal);
      if (!restored || !equalBytes(restored, current.original)) {
        recovery = null;
        throw new Error(`rollback verification failed for ${source.path}`);
      }
      resolvedPath = current.path;
      recovery = null;
    } finally {
      deadline.cleanup();
    }
  };
  const readCurrent = async (signal?: AbortSignal) => {
    signal?.throwIfAborted();
    let path = resolvedPath;
    let current = await abortableHostWait(provider.readFile(path, signal), signal);
    if (!current) {
      const candidate = await resolveCaseInsensitivePath(provider, source.path, signal);
      if (!candidate) throw new Error(`${source.path} no longer exists`);
      path = candidate;
      current = await abortableHostWait(provider.readFile(path, signal), signal);
      if (!current) throw new Error(`${source.path} no longer exists`);
    }
    return { path, current };
  };
  const verifyWrite = async (path: string, signal?: AbortSignal): Promise<Uint8Array | null> => {
    const deadline = sourceDeadline(signal, "Source verification timed out");
    try {
      return await abortableHostWait(provider.readFile(path, deadline.signal), deadline.signal);
    } finally {
      deadline.cleanup();
    }
  };
  const validateUnlocked = async (signal: AbortSignal | undefined, retain: RetainSourceMutation) => {
    const deadline = sourceDeadline(signal, "Source validation timed out");
    try {
      deadline.signal.throwIfAborted();
      if (recovery) {
        try {
          await recover(deadline.signal, retain);
        } catch (rollbackError) {
          if (recovery) {
            throw uncertainRollback(source.path, [rollbackError]);
          }
          throw rollbackError;
        }
      }
      const { path, current } = await readCurrent(deadline.signal);
      if (pending && equalBytes(current, pending.data)) {
        resolvedPath = path;
        expected = pending.text;
        releasePending();
        return current;
      }
      if (normalize(decodeProjectText(current)) !== expected) {
        releasePending();
        throw new Error(`${source.path} changed outside Brera; reload the source before saving`);
      }
      resolvedPath = path;
      releasePending();
      return current;
    } finally {
      deadline.cleanup();
    }
  };
  return {
    label,
    writable: provider.capabilities.write,
    get lastWrite() { return lastWrite; },
    async validate(signal) {
      await withSourceMutationLock(
        provider,
        source.path,
        (retain) => validateUnlocked(signal, retain),
        signal,
      );
    },
    async write(text, signal) {
      return await withSourceMutationLock(provider, source.path, async (retain) => {
        lastWrite = null;
        signal?.throwIfAborted();
        const original = await validateUnlocked(signal, retain);
        const encoded = encodeEditedSource(original, text);
        const digest = await digestBytes(encoded);
        signal?.throwIfAborted();
        const attempted = { data: encoded, text: normalize(text), path: resolvedPath };
        pending = attempted;
        let preconditionFailed = false;
        try {
          const deadline = sourceDeadline(signal, "Source write timed out");
          let settled = false;
          const attempt = Promise.resolve().then<boolean | void>(() => provider.writeFileIfUnchanged
            ? provider.writeFileIfUnchanged(resolvedPath, encoded, original, deadline.signal)
            : provider.writeFileAtomic?.(resolvedPath, encoded, deadline.signal) ??
              provider.writeFile(resolvedPath, encoded, deadline.signal)
          ).finally(() => { settled = true; });
          retain(attempt);
          try {
            let accepted: boolean | void;
            try {
              accepted = await abortableHostWait(attempt, deadline.signal);
            } catch (error) {
              if (!settled && deadline.signal.aborted) {
                await new Promise<void>((resolve) => setTimeout(resolve, 0));
                if (!settled) throw new SourceWriteUncertainError(source.path, error);
              }
              throw error;
            }
            if (accepted === false) {
              preconditionFailed = true;
              releasePending();
              throw new Error(`${source.path} changed outside Brera; reload the source before saving`);
            }
          } finally {
            deadline.cleanup();
          }
        } catch (error) {
          if (preconditionFailed || error instanceof SourceWriteUncertainError) throw error;
          if (error instanceof ConditionalWriteUnsupportedError) {
            releasePending();
            throw error;
          }
          let stored: Uint8Array | null;
          try {
            stored = await verifyWrite(resolvedPath, signal);
          } catch (verificationError) {
            throw new SourceWriteUncertainError(source.path, verificationError);
          }
          if (stored && equalBytes(stored, encoded)) {
            lastWrite = { provider, path: attempted.path, digest };
            expected = attempted.text;
            releasePending();
            return { committed: true } as const;
          }
          if (stored && equalBytes(stored, original)) {
            if (isWriteUncertain(error) || signal?.aborted || error instanceof DOMException && (error.name === "AbortError" || error.name === "TimeoutError")) {
              throw new SourceWriteUncertainError(source.path, error);
            }
            releasePending();
            throw error;
          }
          if (!provider.restoreFileIfOwned) {
            throw new SourceWriteUncertainError(source.path, new Error("write failed and the source differs from both versions", { cause: error }));
          }
          pending = null;
          recovery = { original, written: encoded, path: resolvedPath, restored: false, reconcile: false };
          try {
            await recover(signal, retain);
          } catch (rollbackError) {
            if (!recovery) provider.releaseFileWriteOwnership?.(attempted.path, encoded);
            throw uncertainRollback(source.path, [error, rollbackError]);
          }
          throw error;
        }
        let stored: Uint8Array | null;
        try {
          stored = await verifyWrite(resolvedPath, signal);
        } catch (error) {
          throw new SourceWriteUncertainError(source.path, error);
        }
        if (stored && equalBytes(stored, encoded)) {
          lastWrite = { provider, path: attempted.path, digest };
          expected = attempted.text;
          releasePending();
          if (signal?.aborted) return { committed: true } as const;
          return;
        }
        const error = new Error(`write verification failed for ${source.path}`);
        if (stored && equalBytes(stored, original)) {
          releasePending();
          throw error;
        }
        if (!provider.restoreFileIfOwned) {
          throw new SourceWriteUncertainError(source.path, error);
        }
        pending = null;
        recovery = { original, written: encoded, path: resolvedPath, restored: false, reconcile: false };
        try {
          await recover(signal, retain);
        } catch (rollbackError) {
          if (!recovery) provider.releaseFileWriteOwnership?.(attempted.path, encoded);
          throw uncertainRollback(source.path, [error, rollbackError]);
        }
        throw error;
      }, signal);
    },
  };
}

async function resolveCaseInsensitivePath(
  provider: FileProvider,
  path: string,
  signal?: AbortSignal,
): Promise<string | null> {
  let parent = "";
  const parts = path.split("/").filter(Boolean);
  for (const [index, part] of parts.entries()) {
    signal?.throwIfAborted();
    const listed = await abortableHostWait(provider.list(parent, signal), signal);
    const entries = new Map(listed.map((entry) => [entry.path, entry] as const));
    const entry = selectCaseInsensitiveEntry([...entries.values()], part, path);
    if (!entry) return null;
    if (index === parts.length - 1) {
      return entry.directory ? null : entry.path;
    }
    if (!entry.directory) return null;
    parent = entry.path;
  }
  return null;
}

function withSourceMutationLock<T>(
  provider: FileProvider,
  path: string,
  operation: (retain: RetainSourceMutation) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  signal?.throwIfAborted();
  let paths = sourceMutationTails.get(provider);
  if (!paths) {
    paths = new Map();
    sourceMutationTails.set(provider, paths);
  }
  const key = path.toLowerCase();
  const previous = paths.get(key);
  const tail = previous ?? Promise.resolve();
  let startedResolve!: () => void;
  const started = new Promise<void>((resolve) => {
    startedResolve = resolve;
  });
  const retained: Promise<void>[] = [];
  let cancelled = false;
  let cancellation: unknown;
  const result = tail.then(async () => {
    startedResolve();
    if (cancelled) throw cancellation;
    signal?.throwIfAborted();
    return operation((pending) => retained.push(pending.then(() => undefined, () => undefined)));
  });
  const settled = result.then(() => Promise.all(retained), () => Promise.all(retained)).then(() => undefined);
  paths.set(key, settled);
  void settled.then(() => {
    if (paths?.get(key) === settled) paths.delete(key);
  });
  void result.catch(() => undefined);
  if (!previous) return result;
  const deadline = sourceDeadline(signal, "Waiting for a previous source write timed out");
  return abortableHostWait(started, deadline.signal)
    .catch((error: unknown) => {
      cancelled = true;
      cancellation = error;
      if (error instanceof DOMException && error.name === "TimeoutError" && !signal?.aborted) {
        throw new SourceWriteUncertainError(path, error);
      }
      throw error;
    })
    .finally(deadline.cleanup)
    .then(() => result);
}

function normalize(text: string): string {
  return text.replace(/\r\n?/g, "\n");
}

export function encodeEditedSource(original: Uint8Array, text: string): Uint8Array {
  return encodeEditedText(original, text);
}

function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  return (
    left.length === right.length &&
    left.every((value, index) => value === right[index])
  );
}
