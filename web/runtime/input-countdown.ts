import type { ConsoleModel } from "./console-model.js";

export class InputCountdown {
  #timer: number | undefined;

  constructor(
    private readonly model: () => ConsoleModel,
    private readonly remaining: () => number | null,
    private readonly redraw: () => void,
  ) {}

  schedule(): void {
    this.dispose();
    if (this.remaining() === null || !this.line()) return;
    this.#timer = globalThis.setTimeout(() => {
      this.#timer = undefined;
      this.capture();
      this.redraw();
    }, 100);
  }

  capture(): string | null {
    const remaining = this.remaining();
    if (remaining === null) return null;
    const text = `Remaining ${(Math.max(0, remaining) / 1000).toFixed(1)}`;
    return this.restore(text) ? text : null;
  }

  restore(text: string): boolean {
    const line = this.line();
    if (!line || !/^Remaining \d{1,7}\.\d$/u.test(text)) return false;
    this.model().updateLastSingleLine(line.id, text);
    return true;
  }

  dispose(): void {
    globalThis.clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  private line() {
    const line = this.model().lines.at(-1);
    return line?.single && /^Remaining \d{1,7}\.\d$/u.test(line.text) ? line : null;
  }
}
