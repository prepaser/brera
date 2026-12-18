import type { ConsoleSnapshot } from "./console-model.js";
import type { RuntimeInspection, RuntimeState } from "./controller.js";
import { digest } from "./replay.js";

export interface DiagnosticsContext {
  build: string;
  protocol: number;
  projectFingerprint: string;
  runtimeState: RuntimeState;
  input: { kind: string; generation: string; acceptsValue: boolean } | null;
  recentReplay: { enabled: boolean; steps: number; bytes: number };
}

export async function createRedactedDiagnostics(
  inspection: RuntimeInspection,
  consoleState: ConsoleSnapshot,
  context: DiagnosticsContext,
): Promise<unknown> {
  return {
    kind: "brera-diagnostics",
    version: 1,
    ...context,
    compile: inspection.compileStats,
    skippedFunctions: inspection.skippedFunctions.length,
    execution: {
      functionCount: inspection.execution.functions.length,
      builtins: inspection.execution.builtins,
      specialCapabilities: inspection.execution.specialCapabilities,
    },
    approximations: inspection.approximations.map(({ builtin, reason, count }) => ({
      builtin,
      reason,
      count,
    })),
    frames: await Promise.all(
      inspection.frames.map(async ({ function: name, span }) => ({
        functionId: await digest(new TextEncoder().encode(name)),
        location: { line: span.line, column: span.column },
      })),
    ),
    console: {
      columns: consoleState.columns,
      historyRows: consoleState.history.length,
      openSegments: consoleState.open.length,
      pendingChoices: consoleState.pendingChoices.length,
      activeChoiceGeneration: consoleState.activeChoiceGeneration,
      transientRows: consoleState.history.filter(({ transient }) => transient).length,
    },
  };
}
