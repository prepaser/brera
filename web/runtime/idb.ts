export type IdbRequest<T> = IDBRequest<T>;

export interface IdbUpgradeContext {
  readonly database: IDBDatabase;
  readonly transaction: IDBTransaction;
  readonly oldVersion: number;
  readonly newVersion: number | null;
}

export interface IdbOpenOptions {
  readonly version?: number;
  readonly upgrade?: (context: IdbUpgradeContext) => void;
  readonly signal?: AbortSignal;
}

export class IdbError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "IdbError";
  }
}

export function openIdbDatabase(
  name: string,
  options: IdbOpenOptions = {},
): Promise<IDBDatabase> {
  if (typeof indexedDB === "undefined") {
    return Promise.reject(new IdbError("IndexedDB is unavailable"));
  }
  const { version, upgrade, signal } = options;
  if (signal?.aborted) {
    return Promise.reject(new DOMException("The operation was aborted", "AbortError"));
  }
  return new Promise((resolve, reject) => {
    let settled = false;
    let opened: IDBDatabase | undefined;
    const request = version === undefined
      ? indexedDB.open(name)
      : indexedDB.open(name, version);
    const closeLate = (): void => {
      opened?.close();
      opened = undefined;
    };
    const cleanup = (): void => {
      signal?.removeEventListener("abort", abort);
    };
    const finish = (error?: unknown): void => {
      if (settled) {
        closeLate();
        return;
      }
      settled = true;
      cleanup();
      if (error !== undefined) {
        closeLate();
        reject(error instanceof Error ? error : new IdbError(String(error)));
        return;
      }
      resolve(opened!);
    };
    const abort = (): void => {
      try {
        request.result?.close();
      } catch {
        // The request may not have produced a database yet.
      }
      finish(new DOMException("The operation was aborted", "AbortError"));
    };
    signal?.addEventListener("abort", abort, { once: true });
    request.onupgradeneeded = (event) => {
      if (!upgrade) return;
      try {
        const versionEvent = event as IDBVersionChangeEvent | undefined;
        upgrade({
          database: request.result,
          transaction: request.transaction!,
          oldVersion: versionEvent?.oldVersion ?? 0,
          newVersion: versionEvent?.newVersion ?? version ?? null,
        });
      } catch (error) {
        try {
          request.transaction?.abort();
        } catch {
          // The request error below carries the failure.
        }
        finish(error);
      }
    };
    request.onsuccess = () => {
      opened = request.result;
      if (settled) {
        closeLate();
        return;
      }
      opened.onversionchange = () => opened?.close();
      finish();
    };
    request.onerror = () => finish(request.error ?? new IdbError(`failed to open ${name}`));
    request.onblocked = () => finish(new IdbError(`opening ${name} is blocked`));
  });
}

export type IdbTransactionOperation<T> = (
  stores: IDBObjectStore,
  transaction: IDBTransaction,
  track: <R>(request: IDBRequest<R>) => IDBRequest<R>,
) => IDBRequest<T> | readonly IDBRequest<unknown>[] | void;

export function runIdbTransaction<T>(
  database: IDBDatabase,
  storeName: string | readonly string[],
  mode: IDBTransactionMode,
  operation: IdbTransactionOperation<T>,
  signal?: AbortSignal,
): Promise<T | undefined> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException("The operation was aborted", "AbortError"));
      return;
    }
    let transaction: IDBTransaction;
    try {
      transaction = database.transaction(storeName, mode);
    } catch (error) {
      reject(error);
      return;
    }
    let settled = false;
    let primary: IDBRequest<T> | undefined;
    const requests: IDBRequest<unknown>[] = [];
    const cleanup = (): void => signal?.removeEventListener("abort", abort);
    const finish = (error?: unknown, value?: T): void => {
      if (settled) return;
      settled = true;
      cleanup();
      if (error !== undefined) {
        reject(error instanceof Error ? error : new IdbError(String(error)));
      } else {
        resolve(value);
      }
    };
    const abort = (): void => {
      try {
        transaction.abort();
      } catch {
        // The transaction may already be complete.
      }
      finish(new DOMException("The operation was aborted", "AbortError"));
    };
    const track = <R>(request: IDBRequest<R>): IDBRequest<R> => {
      requests.push(request as IDBRequest<unknown>);
      const onError = (): void => {
        finish(request.error ?? new IdbError("IndexedDB request failed"));
      };
      if (typeof request.addEventListener === "function") {
        request.addEventListener("error", onError);
      } else {
        const previous = request.onerror;
        request.onerror = (event) => {
          previous?.call(request, event);
          onError();
        };
      }
      return request;
    };
    signal?.addEventListener("abort", abort, { once: true });
    try {
      const store = transaction.objectStore(
        typeof storeName === "string" ? storeName : storeName[0]!,
      );
      const result = operation(store, transaction, track);
      if (Array.isArray(result)) {
        for (const request of result) track(request);
      } else if (result !== undefined) {
        primary = track(result as IDBRequest<T>);
      }
    } catch (error) {
      try {
        transaction.abort();
      } catch {
        // Preserve the operation error.
      }
      finish(error);
      return;
    }
    transaction.oncomplete = () => {
      finish(undefined, primary?.result as T | undefined);
    };
    const onTransactionError = (): void => {
      finish(transaction.error ?? new IdbError("IndexedDB transaction failed"));
    };
    const onTransactionAbort = (): void => {
      finish(transaction.error ?? new IdbError("IndexedDB transaction aborted"));
    };
    if (typeof transaction.addEventListener === "function") {
      transaction.addEventListener("error", onTransactionError);
      transaction.addEventListener("abort", onTransactionAbort);
    } else {
      transaction.onerror = () => {
        onTransactionError();
      };
      transaction.onabort = onTransactionAbort;
    }
  });
}

export function deleteIdbDatabase(name: string, signal?: AbortSignal): Promise<void> {
  if (typeof indexedDB === "undefined") {
    return Promise.reject(new IdbError("IndexedDB is unavailable"));
  }
  if (signal?.aborted) {
    return Promise.reject(new DOMException("The operation was aborted", "AbortError"));
  }
  return new Promise((resolve, reject) => {
    let settled = false;
    const request = indexedDB.deleteDatabase(name);
    const cleanup = (): void => signal?.removeEventListener("abort", abort);
    const finish = (error?: unknown): void => {
      if (settled) return;
      settled = true;
      cleanup();
      if (error === undefined) resolve();
      else reject(error instanceof Error ? error : new IdbError(String(error)));
    };
    const abort = (): void => finish(new DOMException("The operation was aborted", "AbortError"));
    signal?.addEventListener("abort", abort, { once: true });
    request.onsuccess = () => finish();
    request.onerror = () => finish(request.error ?? new IdbError(`failed to delete ${name}`));
    request.onblocked = () => finish(new IdbError(`deleting ${name} is blocked`));
  });
}
