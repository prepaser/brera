import { abortableHostWait } from "./runtime-helpers.js";

export function createLaunchTransaction(options: {
  readonly signal: AbortSignal;
  readonly isCurrent: () => boolean;
  readonly dispose: () => Promise<void>;
}) {
  let committed = false;
  let aborted = false;
  let disposal: Promise<void> | undefined;
  const check = () => {
    options.signal.throwIfAborted();
    if (aborted || !options.isCurrent()) throw new DOMException("Launch superseded", "AbortError");
  };
  return {
    async wait<T>(operation: Promise<T>): Promise<T> {
      const result = await abortableHostWait(operation, options.signal);
      check();
      return result;
    },
    commit(): void {
      check();
      committed = true;
    },
    abort(): Promise<void> {
      if (committed) return Promise.resolve();
      aborted = true;
      if (!disposal) {
        const pending = Promise.resolve().then(options.dispose);
        disposal = pending;
        void pending.catch(() => { if (disposal === pending) disposal = undefined; });
      }
      return disposal;
    },
  };
}
