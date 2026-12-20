import type { ScanProgress } from "./project-scan.js";
import type { ProviderRequestOptions } from "./provider-types.js";
import type { LocalReadTiming } from "./launch-timing.js";

export interface RevisionOptions extends ProviderRequestOptions {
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

function describe(progress: Progress): string[] {
  const parts: string[] = [];
  if (progress.stage === "verify") {
    parts.push("Verifying project", progress.phase, count(progress.updates, "update"));
  } else {
    parts.push(progress.extension ? "Scanning extension" : "Scanning project");
    switch (progress.stage) {
      case "list":
        parts.push("listing", count(progress.completedDirectories, "dir"), count(progress.discoveredEntries, "entry", "entries"));
        break;
      case "read":
        parts.push("reading", `${progress.completedFiles}/${progress.discoveredFiles}\u00a0files`);
        break;
      case "complete":
        parts.push("complete", count(progress.completedFiles, "file"));
        break;
      default:
        parts.push(progress.stage);
    }
    if (progress.pending) parts.push(`${progress.pending}\u00a0pending`);
  }
  if (progress.processedBytes) parts.push(formatSize(progress.processedBytes));
  return parts;
}

export function createScanStatus(
  signal: AbortSignal,
  current: () => boolean,
  render: (text: string, progress: Progress) => void,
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
    const parts = describe(latest);
    parts.push(`${elapsed}s`);
    if (elapsed >= 5 && latest.stage === "read" && !latest.extension) {
      const mean = localReads.mean();
      if (mean) parts.push(`open\u00a0${Math.round(mean.open)}\u00a0ms`, `data\u00a0${Math.round(mean.data)}\u00a0ms`);
    }
    if (idle >= 2) parts.push(`idle\u00a0${idle}s`);
    render(parts.join("\u00a0· "), latest);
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
