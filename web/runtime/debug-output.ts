import type { OutputOp } from "./protocol.js";

export const MAX_DEBUG_OUTPUT_LENGTH = 1_000_000;

export class DebugOutput {
  #text = "";

  constructor(
    private readonly panel: HTMLElement | null,
    private readonly output: HTMLElement | null,
  ) {}

  apply(ops: readonly OutputOp[]): OutputOp[] {
    const normal: OutputOp[] = [];
    let changed = false;
    for (const op of ops) {
      if (op.op === "debugText") {
        this.append(op.text);
        changed = true;
      } else if (op.op === "debugNewline") {
        this.append("\n");
        changed = true;
      } else if (op.op === "debugClear") {
        this.#text = "";
        changed = true;
      } else {
        normal.push(op);
      }
    }
    if (changed) this.render();
    return normal;
  }

  reset(): void {
    this.#text = "";
    if (this.output) this.output.textContent = "";
    if (this.panel) this.panel.hidden = true;
  }

  private render(): void {
    if (this.panel) this.panel.hidden = false;
    if (!this.output) return;
    this.output.textContent = this.#text;
    this.panel?.scrollTo({ top: this.panel.scrollHeight });
  }

  private append(value: string): void {
    if (value.length >= MAX_DEBUG_OUTPUT_LENGTH) {
      this.#text = validTail(value, MAX_DEBUG_OUTPUT_LENGTH);
      return;
    }
    const keep = MAX_DEBUG_OUTPUT_LENGTH - value.length;
    if (this.#text.length > keep) this.#text = validTail(this.#text, keep);
    this.#text += value;
  }
}

function validTail(value: string, length: number): string {
  let start = Math.max(0, value.length - length);
  const unit = value.charCodeAt(start);
  if (unit >= 0xdc00 && unit <= 0xdfff) start += 1;
  return value.slice(start);
}
