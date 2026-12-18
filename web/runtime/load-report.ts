import type { RuntimeLoadReport } from "./runtime-types.js";

const MAX_SKIPPED_DETAILS = 8;

export function formatLoadReport({ stats, elapsedMs, cacheHit }: RuntimeLoadReport): string {
  const bytes = Number(stats.sourceBytes);
  const size = bytes < 1024 * 1024
    ? `${(bytes / 1024).toFixed(1)} KiB`
    : `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  const skipped = stats.skippedFunctions > 0 ? ` · ${stats.skippedFunctions} skipped` : "";
  return `Loaded${cacheHit ? " from cache" : ""} ${stats.sourceCount} sources (${size}) · ${stats.callableFunctions}/${stats.functionCount} functions${skipped} · ${stats.instructionCount} instructions · ${Math.max(0, elapsedMs).toFixed(0)} ms`;
}

export function formatLoadReportDetails(report: RuntimeLoadReport): string {
  const summary = formatLoadReport(report);
  if (report.stats.skippedFunctions === 0) return summary;
  const skipped = report.skippedFunctions ?? [];
  if (skipped.length === 0) {
    return `${summary}\nPartial compile: ${report.stats.skippedFunctions} function(s) skipped; open Editor diagnostics for details.`;
  }
  const details = skipped.slice(0, MAX_SKIPPED_DETAILS).map(({ name, diagnostics }) => {
    const reason = diagnostics.find(({ severity }) => severity === "error") ?? diagnostics[0];
    return reason ? `${name}: ${reason.code} ${reason.message}` : name;
  });
  const remaining = skipped.length - details.length;
  if (remaining > 0) details.push(`… ${remaining} more skipped function(s)`);
  return `${summary}\nSkipped functions:\n${details.join("\n")}`;
}
