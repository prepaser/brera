import type { ProviderKind } from "./provider-types.js";

export class LocalReadTiming {
  #files = 0;
  #bytes = 0;
  #cached = 0;
  #openMs = 0;
  #dataMs = 0;

  readonly record = (openMs: number, dataMs: number, cached: boolean, bytes: number): void => {
    this.#files++;
    this.#bytes += bytes;
    if (cached) this.#cached++;
    this.#openMs += openMs;
    this.#dataMs += dataMs;
  };

  report(label: string): string {
    if (!this.#files) return "";
    return `\n${label} · ${this.#files} ${this.#files === 1 ? "check" : "checks"} · ${this.#cached} reused · ${this.#bytes} B · open ${Math.round(this.#openMs)} ms · data ${Math.round(this.#dataMs)} ms`;
  }

  mean(): { open: number; data: number } | undefined {
    if (!this.#files) return;
    return { open: this.#openMs / this.#files, data: this.#dataMs / this.#files };
  }
}

export class LaunchTiming {
  readonly #lines: string[];
  readonly #start: number;
  readonly localReads = new LocalReadTiming();
  readonly resourceReads = new LocalReadTiming();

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
    const lines = this.#lines.join("\n") + this.resourceReads.report("Local resources") + this.localReads.report("Local sources");
    const mean = this.localReads.mean();
    if (!mean) return lines;
    return lines + `\nMean per file · open ${mean.open.toFixed(1)} ms · data ${mean.data.toFixed(1)} ms`;
  }
}
