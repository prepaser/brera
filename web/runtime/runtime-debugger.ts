import type { DebugBreakpoint, DebugCommand } from "./protocol.js";
import type { RuntimeState } from "./runtime-types.js";

export function cloneDebugBreakpoints(
  breakpoints: readonly DebugBreakpoint[],
): DebugBreakpoint[] {
  return breakpoints.map((breakpoint) => ({ ...breakpoint }));
}

export function debuggerCommandRequiresPause(
  command: DebugCommand,
  state: RuntimeState,
): boolean {
  return command !== "pause" && state !== "paused";
}
