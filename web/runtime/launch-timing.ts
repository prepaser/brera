import type { ProviderKind } from "./provider-types.js";

export class LaunchTiming {
  readonly #lines: string[];
  readonly #start: number;

  constructor(provider: ProviderKind, start: number) {
    this.#start = start;
    this.#lines = [`Launch · ${provider} · elapsed ms`];
  }

  mark(label: string): void {
    this.#lines.push(`${Math.round(performance.now() - this.#start)}  ${label}`);
  }

  start(label: string): (detail?: string) => void {
    const start = performance.now();
    return (detail) => this.mark(`${label} · ${Math.round(performance.now() - start)} ms${detail ? " · " + detail : ""}`);
  }

  worker(packetBytes: number): (times?: Float64Array) => void {
    const done = this.start("Worker reply");
    this.mark(`Worker send · ${packetBytes} B`);
    return (times) => {
      done();
      const stages = ["Request decode", "Program decode", "Verify", "Install"];
      times?.forEach((ms, i) => this.#lines.push(`    ${stages[i]} · ${ms.toFixed(1)} ms`));
    };
  }

  report(): string {
    return this.#lines.join("\n");
  }
}
