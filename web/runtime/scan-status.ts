import type { ScanProgress } from "./project-scan.js";
import type { ProviderRequestOptions, ScanBatchOptions } from "./provider-types.js";
import type { LocalReadTiming } from "./launch-timing.js";

export interface RevisionOptions extends ProviderRequestOptions, Pick<ScanBatchOptions, "localSources"> {
  onPhase?: (phase: "sources" | "folders" | "resources" | "extensions") => void;
}

interface Verification {
  stage: "verify";
  phase: string;
  updates: number;
  processedBytes: number;
}

type Progress = ScanProgress | Verification;

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes}\u00a0B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)}\u00a0KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)}\u00a0MiB`;
}

function count(n: number, unit: string, plural = unit + "s"): string {
  return `${n}\u00a0${n === 1 ? unit : plural}`;
}

function describe(progress: Progress, clock: string, reads: LocalReadTiming | undefined): string[] {
  const size = progress.processedBytes || progress.stage === "read" ? formatSize(progress.processedBytes) : "";
  if (progress.stage === "verify") {
    return [`Verifying project · ${progress.phase}`, count(progress.updates, "update"), "", size, clock, "", ""];
  }
  const title = progress.extension ? "Scanning extension" : "Scanning project";
  const listing = progress.stage === "list";
  const reading = progress.stage === "read";
  const stage = listing ? "listing" : reading ? "reading" : progress.stage;
  const mean = reading && !progress.extension ? reads?.mean() : undefined;
  let countText = "";
  if (listing) countText = count(progress.completedDirectories, "dir");
  if (reading) countText = `${progress.completedFiles}/${progress.discoveredFiles}\u00a0files`;
  if (progress.stage === "complete") countText = count(progress.completedFiles, "file");
  return [
    `${title} · ${stage}`,
    countText,
    `${progress.pending}\u00a0pending`,
    listing ? count(progress.discoveredEntries, "entry", "entries") : size,
    clock,
    listing ? size : mean ? `open ${Math.round(mean.open)} ms` : "",
    mean ? `data ${Math.round(mean.data)} ms` : "",
  ];
}

export function createScanStatus(
  signal: AbortSignal,
  current: () => boolean,
  render: (fields: string[], progress: Progress) => void,
  localReads: LocalReadTiming,
) {
  const started = performance.now();
  let lastUpdate = started;
  let lastPaint = 0;
  let timer: number | undefined;
  let latest: Progress | undefined;

  function stop(): void {
    clearInterval(timer);
    timer = undefined;
    latest = undefined;
  }

  function paint(): void {
    if (!latest || signal.aborted || !current()) return;
    lastPaint = performance.now();
    const elapsed = Math.floor((lastPaint - started) / 1000);
    const idle = Math.floor((lastPaint - lastUpdate) / 1000);
    const clock = idle >= 2 ? `${elapsed}s · idle ${idle}s` : `${elapsed}s`;
    render(describe(latest, clock, elapsed >= 5 ? localReads : undefined), latest);
  }

  function update(progress: Progress): void {
    if (signal.aborted || !current()) return;
    const changed = !latest || latest.stage !== progress.stage ||
      (latest.stage === "verify" && progress.stage === "verify" && latest.phase !== progress.phase) ||
      (latest.stage !== "verify" && progress.stage !== "verify" && latest.extension !== progress.extension);
    latest = progress;
    lastUpdate = performance.now();
    if (changed || lastUpdate - lastPaint >= 80) paint();
    timer ??= window.setInterval(paint, 1000);
  }

  function verification(): RevisionOptions {
    let progress: Verification = { stage: "verify", phase: "resources", updates: 0, processedBytes: 0 };
    update(progress);
    return {
      signal,
      onPhase(phase) {
        progress = { ...progress, phase, updates: 0, processedBytes: 0 };
        update(progress);
      },
      onProgress(bytes) {
        progress.updates++;
        progress.processedBytes += bytes;
        update(progress);
      },
    };
  }

  signal.addEventListener("abort", stop, { once: true });
  return { update, verification, stop };
}
