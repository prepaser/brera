import type { RuntimeController } from "./controller.js";

const tails = new WeakMap<RuntimeController, Promise<void>>();
let selectionTail = Promise.resolve();

export function coordinateSessionOperation<T>(
  runtime: RuntimeController | null,
  operation: () => Promise<T>,
): Promise<T> {
  const previous = runtime ? tails.get(runtime) ?? Promise.resolve() : selectionTail;
  const result = previous.then(operation, operation);
  const tail = result.then(() => undefined, () => undefined);
  if (runtime) tails.set(runtime, tail);
  else selectionTail = tail;
  return result;
}
