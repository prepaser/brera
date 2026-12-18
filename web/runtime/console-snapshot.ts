import type { RuntimeValue } from "./protocol.js";
import type { ConsoleDivision, ConsoleImage, ConsoleLength, ConsoleLine, ConsoleRectangle, ConsoleSegment, ConsoleSnapshot, ConsoleTooltip } from "./console-types.js";
import { MAX_CONSOLE_SNAPSHOT_NODES, MAX_CONSOLE_SNAPSHOT_TEXT, MAX_CONSOLE_SNAPSHOT_TOTAL_NODES, MAX_CONSOLE_SNAPSHOT_TOTAL_TEXT } from "./console-limits.js";

const MAX_SNAPSHOT_DEPTH = 64;

interface SnapshotValidationState {
  nodes: number;
  textLength: number;
  totalNodes: number;
  totalTextLength: number;
  budgeted: boolean;
  readonly ancestors: WeakSet<object>;
}

export function validateConsoleSnapshot(value: unknown): asserts value is ConsoleSnapshot {
  validateSnapshot(value, {
    nodes: 0,
    textLength: 0,
    totalNodes: 0,
    totalTextLength: 0,
    budgeted: false,
    ancestors: new WeakSet(),
  }, 0);
}

function validateSnapshot(
  value: unknown,
  state: SnapshotValidationState,
  depth: number,
): void {
  if (!value || typeof value !== "object") throw new Error("invalid console snapshot");
  visit(value, state, depth);
  const snapshot = value as Partial<ConsoleSnapshot>;
  try {
    if (snapshot.version !== 1) throw new Error("unsupported console snapshot");
    if (
      !Number.isSafeInteger(snapshot.columns) ||
      (snapshot.columns ?? 0) <= 0 ||
      !Number.isSafeInteger(snapshot.maxLog) || (snapshot.maxLog ?? -1) < 0 ||
      !Number.isSafeInteger(snapshot.nextId) ||
      (snapshot.nextId ?? 0) <= 0 ||
      !Array.isArray(snapshot.history) ||
      !Array.isArray(snapshot.open) ||
      !Array.isArray(snapshot.pendingChoices) ||
      typeof snapshot.redraw !== "boolean" ||
      typeof snapshot.style !== "number" ||
      typeof snapshot.noBreak !== "boolean" ||
      !["LEFT", "CENTER", "RIGHT"].includes(snapshot.alignment ?? "") ||
      typeof snapshot.choicesClickable !== "boolean" ||
      !optionalString(snapshot.choiceInputContext, state) ||
      !optionalInteger(snapshot.color) ||
      !optionalInteger(snapshot.background) ||
      !optionalInteger(snapshot.buttonColor) ||
      !optionalInteger(snapshot.surfaceBackground) ||
      !optionalString(snapshot.font, state) ||
      !optionalInteger(snapshot.position) ||
      !optionalTooltip(snapshot.tooltip, state) ||
      !positiveInteger(snapshot.nextButtonGroup) ||
      (snapshot.buttonGroup !== undefined && (!snapshot.buttonGroup ||
        !positiveInteger(snapshot.buttonGroup.id) || snapshot.buttonGroup.value === undefined ||
        !optionalRuntimeValue(snapshot.buttonGroup.value, state))) ||
      (snapshot.activeChoiceGeneration !== null &&
        !optionalString(snapshot.activeChoiceGeneration, state)) ||
      (snapshot.temporaryLineId !== null &&
        !Number.isSafeInteger(snapshot.temporaryLineId)) ||
      (snapshot.island !== null &&
        (typeof snapshot.island !== "object" || snapshot.island === undefined))
    ) {
      throw new Error("invalid console snapshot");
    }
    state.nodes = 0;
    state.textLength = 0;
    state.budgeted = true;
    checkNodes(state, snapshot.history.length + snapshot.open.length);
    const lineIds = new Set<number>();
    let maxLineId = 0;
    for (const line of snapshot.history) {
      validateConsoleLine(line, state, depth + 1);
      if (line.id <= 0 || lineIds.has(line.id)) {
        throw new Error("invalid console snapshot");
      }
      lineIds.add(line.id);
      maxLineId = Math.max(maxLineId, line.id);
    }
    if ((snapshot.nextId ?? 0) <= maxLineId) throw new Error("invalid console snapshot");
    for (const segment of snapshot.open) validateConsoleSegment(segment, state, depth + 1);
    state.nodes = 0;
    state.textLength = 0;
    checkNodes(state, snapshot.pendingChoices.length);
    for (const segment of snapshot.pendingChoices)
      validateConsoleSegment(segment, state, depth + 1);
    if (snapshot.temporaryLineId !== null) {
      const temporaryLine = snapshot.history.find(({ id }) => id === snapshot.temporaryLineId);
      if (!temporaryLine?.transient) throw new Error("invalid console snapshot");
    }
    if (snapshot.island) {
      state.budgeted = false;
      validateSnapshot(snapshot.island, state, depth + 1);
    }
  } finally {
    leave(value, state);
  }
}

function validateConsoleLine(
  value: unknown,
  state: SnapshotValidationState,
  depth: number,
): asserts value is ConsoleLine {
  if (!value || typeof value !== "object") throw new Error("invalid console line");
  visit(value, state, depth);
  consumeNodes(state);
  const line = value as Partial<ConsoleLine>;
  try {
    if (
      !Number.isSafeInteger(line.id) ||
      !consumeText(line.text, state) ||

      !Array.isArray(line.segments) ||
      !["LEFT", "CENTER", "RIGHT"].includes(line.alignment ?? "") ||
      typeof line.noBreak !== "boolean" ||
      typeof line.single !== "boolean" ||
      typeof line.transient !== "boolean"
    ) {
      throw new Error("invalid console line");
    }
    checkNodes(state, line.segments.length);
    for (const segment of line.segments) validateConsoleSegment(segment, state, depth + 1);
    if (line.text !== line.segments.map((segment) => segment.text).join("")) {
      throw new Error("invalid console line");
    }
  } finally {
    leave(value, state);
  }
}

function validateConsoleSegment(
  value: unknown,
  state: SnapshotValidationState,
  depth: number,
): asserts value is ConsoleSegment {
  if (!value || typeof value !== "object" || typeof (value as ConsoleSegment).text !== "string") {
    throw new Error("invalid console segment");
  }
  visit(value, state, depth);
  consumeNodes(state);
  const segment = value as Partial<ConsoleSegment>;
  try {
    if (
      !consumeText(segment.text, state) ||
      (segment.column !== undefined && !validColumn(segment.column)) ||
      !optionalInteger(segment.color) ||
      !optionalInteger(segment.background) ||
      !optionalInteger(segment.buttonColor) ||
      !optionalString(segment.font, state) ||
      !optionalInteger(segment.style) ||
      !optionalBoolean(segment.noBreak) ||
      !optionalInteger(segment.position) ||
      !optionalRuntimeValue(segment.input, state) ||
      !(segment.inputGeneration === undefined || typeof segment.inputGeneration === "string") ||
      (segment.buttonGroup !== undefined && (!positiveInteger(segment.buttonGroup) || segment.input === undefined)) ||
      !optionalBoolean(segment.plain) ||
      !optionalImage(segment.image, state) ||
      !optionalLength(segment.space) ||
      !optionalRectangle(segment.rectangle) ||
      !optionalDivision(segment.division, state, depth + 1) ||
      (segment.division !== undefined &&
        segment.text !== segment.division.lines.map((line) => line.text).join("\n")) ||
      !optionalTooltip(segment.tooltip, state)
    ) {
      throw new Error("invalid console segment");
    }
  } finally {
    leave(value, state);
  }
}

function consumeNodes(state: SnapshotValidationState, count = 1): void {
  state.nodes += count;
  state.totalNodes += count;
  if (state.nodes > MAX_CONSOLE_SNAPSHOT_NODES || state.totalNodes > MAX_CONSOLE_SNAPSHOT_TOTAL_NODES) {
    throw new Error("console snapshot exceeds node limit");
  }
}

function checkNodes(state: SnapshotValidationState, count: number): void {
  if (state.nodes + count > MAX_CONSOLE_SNAPSHOT_NODES || state.totalNodes + count > MAX_CONSOLE_SNAPSHOT_TOTAL_NODES) {
    throw new Error("console snapshot exceeds node limit");
  }
}

function consumeText(value: unknown, state: SnapshotValidationState): value is string {
  if (typeof value !== "string") return false;
  if (state.budgeted) {
    state.textLength += value.length;
    state.totalTextLength += value.length;
  }
  if (state.textLength > MAX_CONSOLE_SNAPSHOT_TEXT || state.totalTextLength > MAX_CONSOLE_SNAPSHOT_TOTAL_TEXT) {
    throw new Error("console snapshot exceeds text limit");
  }
  return true;
}

function visit(value: object, state: SnapshotValidationState, depth: number): void {
  if (depth > MAX_SNAPSHOT_DEPTH) throw new Error("console snapshot exceeds depth limit");
  if (state.ancestors.has(value)) throw new Error("console snapshot contains a cycle");
  state.ancestors.add(value);
}

function leave(value: object, state: SnapshotValidationState): void {
  state.ancestors.delete(value);
}

function optionalString(value: unknown, state: SnapshotValidationState): boolean {
  return value === undefined || consumeText(value, state);
}

function optionalBoolean(value: unknown): boolean {
  return value === undefined || typeof value === "boolean";
}

function optionalInteger(value: unknown): boolean {
  return value === undefined || Number.isSafeInteger(value);
}

function positiveInteger(value: unknown): boolean {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 && value < Number.MAX_SAFE_INTEGER;
}

function optionalRuntimeValue(value: unknown, state: SnapshotValidationState): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  const runtime = value as Partial<RuntimeValue>;
  return (
    runtime.type === "empty" ||
    (runtime.type === "int" &&
      (typeof runtime.value === "bigint" || Number.isSafeInteger(runtime.value))) ||
    (runtime.type === "string" && consumeText(runtime.value, state))
  );
}

function validColumn(value: NonNullable<ConsoleSegment["column"]>): boolean {
  return value?.op === "column" && typeof value.right === "boolean" &&
    positiveInteger(value.length) && value.length <= MAX_CONSOLE_SNAPSHOT_TEXT &&
    positiveInteger(value.cells) && value.cells <= 2 * value.length &&
    Number.isSafeInteger(value.padding) && value.padding >= 0 && value.padding < value.length;
}

function optionalLength(value: unknown): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  const length = value as Partial<ConsoleLength>;
  return Number.isSafeInteger(length.value) && typeof length.pixels === "boolean";
}

function optionalImage(value: unknown, state: SnapshotValidationState): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  const image = value as Partial<ConsoleImage>;
  return (
    consumeText(image.source, state) &&
    optionalString(image.buttonSource, state) &&
    optionalString(image.mappingSource, state) &&
    Number.isSafeInteger(image.height) &&
    typeof image.heightPx === "boolean" &&
    Number.isSafeInteger(image.width) &&
    typeof image.widthPx === "boolean" &&
    Number.isSafeInteger(image.y) &&
    typeof image.yPx === "boolean"
  );
}

function optionalRectangle(value: unknown): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  const rectangle = value as Partial<ConsoleRectangle>;
  return (
    optionalLength(rectangle.x) &&
    rectangle.x !== undefined &&
    optionalLength(rectangle.y) &&
    rectangle.y !== undefined &&
    optionalLength(rectangle.width) &&
    rectangle.width !== undefined &&
    optionalLength(rectangle.height) &&
    rectangle.height !== undefined &&
    Number.isSafeInteger(rectangle.color) &&
    Number.isSafeInteger(rectangle.buttonColor)
  );
}

function optionalDivision(
  value: unknown,
  state: SnapshotValidationState,
  depth: number,
): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  visit(value, state, depth);
  const division = value as Partial<ConsoleDivision>;

  try {
    if (
      !optionalLength(division.x) ||
      division.x === undefined ||
      !optionalLength(division.y) ||
      division.y === undefined ||
      !optionalLength(division.width) ||
      division.width === undefined ||
      !optionalLength(division.height) ||
      division.height === undefined ||
      !Number.isSafeInteger(division.depth) ||
      !optionalInteger(division.color) ||
      typeof division.relative !== "boolean" ||
      !quad(division.margin, optionalLength) ||
      !quad(division.padding, optionalLength) ||
      !quad(division.border, optionalLength) ||
      !quad(division.radius, optionalLength) ||
      !quad(division.borderColors, optionalInteger) ||
      !consumeText(division.head, state) ||
      !Array.isArray(division.lines)
    ) {
      return false;
    }
    checkNodes(state, division.lines.length);
    const lineIds = new Set<number>();
    for (const line of division.lines) {
      validateConsoleLine(line, state, depth + 1);
      if (lineIds.has(line.id)) return false;
      lineIds.add(line.id);
    }
    return true;
  } catch {
    return false;
  } finally {
    leave(value, state);
  }
}

function optionalTooltip(value: unknown, state: SnapshotValidationState): boolean {
  if (value === undefined) return true;
  if (!value || typeof value !== "object") return false;
  const tooltip = value as Partial<ConsoleTooltip>;
  return (
    consumeText(tooltip.content, state) &&
    typeof tooltip.image === "boolean" &&
    typeof tooltip.custom === "boolean" &&
    Number.isSafeInteger(tooltip.foreground) &&
    Number.isSafeInteger(tooltip.background) &&
    Number.isSafeInteger(tooltip.delay) &&
    Number.isSafeInteger(tooltip.duration) &&
    consumeText(tooltip.font, state) &&
    Number.isFinite(tooltip.fontSize) &&
    Number.isSafeInteger(tooltip.format)
  );
}


function quad(
  value: unknown,
  item: (value: unknown) => boolean,
): boolean {
  return Array.isArray(value) && (value.length === 0 || value.length === 4) && value.every(item);
}
