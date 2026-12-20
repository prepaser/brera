import { abortableHostWait } from "./runtime-helpers.js";
import { pauseRuntimeForSelection, type RuntimeController, type RuntimeSelectionPause } from "./controller.js";

export class SelectionOperation {
  readonly #controller = new AbortController();
  readonly signal = this.#controller.signal;

  constructor(readonly epoch: number) {}

  wait<T>(operation: Promise<T>): Promise<T> {
    return abortableHostWait(operation, this.signal);
  }

  cancel(message = "Selection cancelled"): void {
    this.#controller.abort(new DOMException(message, "AbortError"));
  }
}

export class ProjectSelectionLease extends SelectionOperation {
  readonly startedAt = performance.now();
  #committed = false;
  #pause: RuntimeSelectionPause | null;

  constructor(
    epoch: number,
    readonly owner: RuntimeController | null,
    previous: ProjectSelectionLease | null,
  ) {
    super(epoch);
    this.#pause = previous?.takePause(owner) ?? (owner ? pauseRuntimeForSelection(owner) : null);
  }

  get ready(): Promise<void> {
    return this.#pause?.readyForReplacement ?? Promise.resolve();
  }

  get replacementRevision(): number {
    return this.#pause?.replacementRevision() ?? 0;
  }

  canReplace(): boolean {
    return this.#pause?.canReplace() ?? true;
  }

  get committed(): boolean {
    return this.#committed;
  }

  commit(): void {
    this.signal.throwIfAborted();
    this.#committed = true;
  }

  takePause(owner: RuntimeController | null): RuntimeSelectionPause | null {
    if (owner !== this.owner) return null;
    const pause = this.#pause;
    this.#pause = null;
    return pause;
  }
}
