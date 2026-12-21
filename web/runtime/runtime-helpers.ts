export interface LinkedAbortSignal {
  readonly signal: AbortSignal;
  readonly cleanup: () => void;
}

export function linkAbortSignals(
  owner: AbortSignal,
  caller?: AbortSignal,
): LinkedAbortSignal {
  if (!caller || caller === owner) {
    return { signal: caller ?? owner, cleanup: () => undefined };
  }
  const controller = new AbortController();
  const abort = (source: AbortSignal): void => controller.abort(source.reason);
  const abortOwner = (): void => abort(owner);
  const abortCaller = (): void => abort(caller);
  if (owner.aborted) abortOwner();
  else if (caller.aborted) abortCaller();
  else {
    owner.addEventListener("abort", abortOwner, { once: true });
    caller.addEventListener("abort", abortCaller, { once: true });
  }
  return {
    signal: controller.signal,
    cleanup: () => {
      owner.removeEventListener("abort", abortOwner);
      caller.removeEventListener("abort", abortCaller);
    },
  };
}

export function abortableHostWait<T>(
  operation: Promise<T>,
  signal?: AbortSignal,
  onLateValue?: (value: T) => void,
): Promise<T> {
  if (!signal) return operation;
  const closeLateValue = (value: T): void => {
    try {
      onLateValue?.(value);
    } catch {
      // Late cleanup must not create an unhandled rejection.
    }
  };
  const observeLateSettlement = (): void => {
    void operation.then(
      closeLateValue,
      () => undefined,
    );
  };
  if (signal.aborted) {
    observeLateSettlement();
    return Promise.reject(signal.reason);
  }
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const abort = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(signal.reason);
    };
    const cleanup = () => signal.removeEventListener("abort", abort);
    signal.addEventListener("abort", abort, { once: true });
    if (signal.aborted) {
      abort();
      return;
    }
    void operation.then(
      (value) => {
        if (settled) {
          closeLateValue(value);
          return;
        }
        settled = true;
        cleanup();
        resolve(value);
      },
      (error: unknown) => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(error);
      },
    );
  });
}

export function abortableTimer(
  milliseconds: number,
  signal: AbortSignal,
): Promise<void> {
  if (signal.aborted) return Promise.reject(signal.reason);
  return new Promise<void>((resolve, reject) => {
    const timer = globalThis.setTimeout(() => {
      cleanup();
      resolve();
    }, milliseconds);
    const abort = () => {
      globalThis.clearTimeout(timer);
      cleanup();
      reject(signal.reason);
    };
    const cleanup = () => signal.removeEventListener("abort", abort);
    signal.addEventListener("abort", abort, { once: true });
  });
}

export function timeBudget() {
  let deadline = performance.now() + 12;
  let yielding: Promise<void> | undefined;
  return async (signal?: AbortSignal) => {
    signal?.throwIfAborted();
    if (yielding || performance.now() >= deadline) {
      await (yielding ??= schedulerYield().then(() => {
        deadline = performance.now() + 12;
        yielding = undefined;
      }));
      signal?.throwIfAborted();
    }
  };
}

export function schedulerYield(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
export function localClockMilliseconds(date: Date): bigint {
  return BigInt(date.getTime()) - BigInt(date.getTimezoneOffset()) * 60_000n + 62_135_596_800_000n;
}
