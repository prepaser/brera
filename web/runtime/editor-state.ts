import type { DebugBreakpoint, RuntimeValue, VmEvent } from "./protocol.js";
import type { Text } from "@codemirror/state";

export interface EditorBreakpoint extends DebugBreakpoint {
  resolved: boolean;
}

export type DebugPauseEvent = Extract<VmEvent, { type: "debugPause" }>;

export interface EditorDraft {
  text: string;
  baseline: string;
  jsonString?: boolean;
  mutationTarget?: string;
}

export interface EditorSourceDraft {
  text: string | Text;
  baseline: string;
}

export class EditorDebugState {
  #breakpoints: EditorBreakpoint[] = [];
  #nextBreakpoint = 1;
  #breakpointEpoch = 0;
  #pause: DebugPauseEvent | null = null;
  #watchEpoch = 0;
  readonly #watches = new Map<string, { current: string; previous: string }>();

  get breakpoints(): readonly EditorBreakpoint[] {
    return this.#breakpoints;
  }

  get nextBreakpoint(): number {
    return this.#nextBreakpoint;
  }

  get pause(): DebugPauseEvent | null {
    return this.#pause;
  }

  get watches(): ReadonlyMap<string, { current: string; previous: string }> {
    return this.#watches;
  }

  setPause(pause: DebugPauseEvent | null): void {
    this.#pause = pause;
    this.#watchEpoch += 1;
  }

  bumpWatchEpoch(): number {
    return ++this.#watchEpoch;
  }

  #beginBreakpointSync(): number {
    return ++this.#breakpointEpoch;
  }

  async syncBreakpoints(
    configure: (breakpoints: readonly DebugBreakpoint[]) => Promise<
      readonly { id: number; resolved: boolean }[]
    >,
  ): Promise<boolean> {
    const epoch = this.#beginBreakpointSync();
    const breakpoints = this.#breakpoints.map(({ resolved: _resolved, ...breakpoint }) => ({
      ...breakpoint,
    }));
    let resolutions: readonly { id: number; resolved: boolean }[];
    try {
      resolutions = await configure(breakpoints);
    } catch (error) {
      if (epoch !== this.#breakpointEpoch) return false;
      throw error;
    }
    if (epoch !== this.#breakpointEpoch) return false;
    this.applyBreakpointResolutions(
      new Map(resolutions.map((value) => [value.id, value.resolved])),
    );
    return true;
  }

  applyBreakpointResolutions(resolved: ReadonlyMap<number, boolean>): void {
    for (const breakpoint of this.#breakpoints) {
      breakpoint.resolved = resolved.get(breakpoint.id) ?? false;
    }
  }

  replaceBreakpoints(breakpoints: EditorBreakpoint[]): void {
    this.#breakpoints = breakpoints;
  }

  toggleBreakpoint(source: number, line: number): void {
    const index = this.#breakpoints.findIndex(
      (breakpoint) => breakpoint.source === source && breakpoint.line === line,
    );
    if (index >= 0) {
      this.#breakpoints.splice(index, 1);
      return;
    }
    this.#breakpoints.push({
      id: this.#nextBreakpoint++,
      source,
      line,
      condition: null,
      enabled: true,
      resolved: false,
    });
  }

  addWatch(expression: string): boolean {
    if (this.#watches.has(expression)) return false;
    this.#watches.set(expression, { current: "", previous: "" });
    return true;
  }

  removeWatch(expression: string): void {
    this.#watches.delete(expression);
  }

  #beginWatchEvaluation(): number {
    return ++this.#watchEpoch;
  }

  async evaluateWatches(
    evaluate: (expression: string) => Promise<RuntimeValue>,
  ): Promise<boolean> {
    const pause = this.#pause;
    if (!pause) return false;
    const epoch = this.#beginWatchEvaluation();
    for (const [expression, value] of this.#watches) {
      const previous = value.current;
      let current: string;
      try {
        const result = await evaluate(expression);
        current = result.type === "empty" ? "" : String(result.value);
      } catch (error) {
        current = error instanceof Error ? `! ${error.message}` : `! ${String(error)}`;
      }
      if (epoch !== this.#watchEpoch || pause !== this.#pause) {
        return false;
      }
      if (this.#watches.get(expression) !== value) continue;
      value.previous = previous;
      value.current = current;
    }
    return true;
  }

  reset(): void {
    this.#breakpoints = [];
    this.#nextBreakpoint = 1;
    this.#pause = null;
    this.#watches.clear();
    this.#breakpointEpoch += 1;
    this.#watchEpoch += 1;
  }
}

export class EditorDraftState {
  #sourceBusy = false;
  #sourceWriteController: AbortController | null = null;
  #sourceSelectionOverride: string | undefined;
  readonly #variableDrafts = new Map<string, EditorDraft>();
  readonly #sourceDrafts = new Map<string, EditorSourceDraft>();
  readonly #temporaryEdits = new Map<string, string>();

  get sourceBusy(): boolean {
    return this.#sourceBusy;
  }

  get sourceSelectionOverride(): string | undefined {
    return this.#sourceSelectionOverride;
  }

  get variableDrafts(): ReadonlyMap<string, EditorDraft> {
    return this.#variableDrafts;
  }

  get sourceDrafts(): ReadonlyMap<string, EditorSourceDraft> {
    return this.#sourceDrafts;
  }

  get temporaryEdits(): ReadonlyMap<string, string> {
    return this.#temporaryEdits;
  }

  setSourceSelectionOverride(value: string | undefined): void {
    this.#sourceSelectionOverride = value;
  }

  setVariableDraft(name: string, draft: EditorDraft): void {
    this.#variableDrafts.set(name, draft);
  }

  deleteVariableDraft(name: string): void {
    this.#variableDrafts.delete(name);
  }

  setSourceDraft(key: string, draft: EditorSourceDraft): void {
    this.#sourceDrafts.set(key, draft);
  }

  deleteSourceDraft(key: string): void {
    this.#sourceDrafts.delete(key);
  }

  setTemporaryEdit(key: string, value: string): void {
    this.#temporaryEdits.set(key, value);
  }

  deleteTemporaryEdit(key: string): void {
    this.#temporaryEdits.delete(key);
  }

  abortSourceWrite(): void {
    this.#sourceWriteController?.abort();
  }

  beginSourceWrite(): AbortController {
    this.#sourceBusy = true;
    const controller = new AbortController();
    this.#sourceWriteController = controller;
    return controller;
  }

  finishSourceWrite(controller: AbortController): void {
    if (this.#sourceWriteController === controller) {
      this.#sourceWriteController = null;
      this.#sourceBusy = false;
    }
  }

  reset(): void {
    this.abortSourceWrite();
    this.#sourceWriteController = null;
    this.#sourceSelectionOverride = undefined;
    this.#variableDrafts.clear();
    this.#sourceDrafts.clear();
    this.#temporaryEdits.clear();
    this.#sourceBusy = false;
  }
}
