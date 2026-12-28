import type {
  CompileDiagnostic,
  CompileStats,
  HostRequest,
  GraphicsReadCache,
  ProgramBundle,
  ProgramSource,
  ReloadIssue,
  RuntimeValue,
  SkippedFunctionDiagnostic,
  TextBoxCommand,
  VmEvent,
} from "./protocol.js";
import type { HtmlLayoutOperation, HtmlLayoutResult } from "./html-layout.js";
import type { WorkerCompileProgress } from "./transport.js";

export interface RuntimeOptions {
  workerSource?: string;
  stepBudget?: number;
  jitEnabled?: () => boolean;
  hostMutationTimeoutMs?: number;
  workerReadyTimeoutMs?: number;
  workerRequestTimeoutMs?: number;
  workerCompileTimeoutMs?: number;
  onEvent?: (event: VmEvent) => void;
  onDiagnostic?: (diagnostic: CompileDiagnostic) => void;
  onCompileProgress?: (progress: WorkerCompileProgress) => void;
  onLoadReport?: (report: RuntimeLoadReport) => void;
  host?: HostCapabilities;
}

export interface RuntimeLoadReport {
  readonly stats: CompileStats;
  readonly elapsedMs: number;
  readonly cacheHit: boolean;
  readonly skippedFunctions?: readonly SkippedFunctionDiagnostic[];
}

export type SaveHeaderReader = (path: string, signal: AbortSignal) => Promise<Uint8Array | Blob | null>;

export interface HostCapabilities {
  createSaveHeaderReader?(): SaveHeaderReader;
  readFile?(path: string, signal?: AbortSignal): Promise<Uint8Array | null>;
  fileExists?(path: string, signal?: AbortSignal): Promise<boolean>;
  listFiles?(
    path: string,
    recursive: boolean,
    signal?: AbortSignal,
  ): Promise<{ paths: string[]; found: boolean }>;
  directoryExists?(path: string, signal?: AbortSignal): Promise<boolean>;
  writeFile?(
    path: string,
    data: Uint8Array,
    signal?: AbortSignal,
  ): Promise<void>;
  deleteFile?(path: string, signal?: AbortSignal): Promise<void>;
  displayLine?(
    index: bigint | number,
    signal?: AbortSignal,
  ): Promise<string> | string;
  memoryUsage?(signal?: AbortSignal): Promise<bigint>;
  htmlDisplayLine?(index: bigint | number): string;
  htmlPopPrinting?(): string;
  htmlLayout?(
    html: string,
    operation: HtmlLayoutOperation,
    argument: bigint | number,
    signal?: AbortSignal,
    focusColor?: number,
  ): Promise<HtmlLayoutResult> | HtmlLayoutResult;
  outputLog?(
    path: string,
    hideInfo: boolean,
    title: string,
    version: string,
    signal?: AbortSignal,
  ): Promise<void>;
  lineString?(pattern: string): string;
  clientSize?(dimension: "width" | "height"): number;
  activeState?(): boolean;
  keyState?(keyCode: number, triggered: boolean): number;
  mousePosition?(dimension: "x" | "y"): number;
  hoveredButton?(): string;
  textBox?(command: TextBoxCommand, text: string | null): number | string;
  textBoxPosition?(
    x: number | null,
    y: number | null,
    width: number | null,
  ): number;
  fontAvailable?(name: string): boolean;
  spriteCreated?(
    name: string,
    signal?: AbortSignal,
  ): Promise<boolean>;
  spriteIdentity?(
    name: string,
    signal?: AbortSignal,
    animationOnly?: boolean,
  ): Promise<{ created: boolean; generation: number } | null>;
  syncSpriteReferences?(
    generations: readonly number[],
  ): void | Promise<void>;
  spriteState?(
    name: string,
    property: "width" | "height" | "x" | "y",
    signal?: AbortSignal,
  ): Promise<number>;
  audio?(
    command: Extract<HostRequest, { kind: "audio" }>["command"],
    path: string | null,
    value: bigint | number | null,
    signal?: AbortSignal,
  ): Promise<number | void>;
  setBackgroundImage?(
    name: string,
    depth: bigint | number,
    opacity: bigint | number,
    signal?: AbortSignal,
  ): Promise<void>;
  removeBackgroundImage?(name: string, signal?: AbortSignal): void | Promise<void>;
  clearBackgroundImage?(signal?: AbortSignal): void | Promise<void>;
  graphics?(
    command: Extract<HostRequest, { kind: "graphics" }>["command"],
    arguments_: readonly RuntimeValue[],
    signal?: AbortSignal,
    spriteIdentity?: number,
    selectedSpriteIdentity?: number,
  ): Promise<number | string | readonly number[]>;
  graphicsReadPixels?(id: number, x: number, y: number, size?: 32 | 256): GraphicsReadCache | null;
  dispose?(): void;
}

export interface VariablePage {
  offset: number;
  limit: number;
  filters: readonly string[];
}

export interface RuntimeInspection {
  hasMoreVariables?: boolean;
  variables: ReadonlyMap<string, RuntimeValue>;
  readOnlyVariables?: ReadonlySet<string>;
  mutationTargets: ReadonlyMap<string, string>;
  targetValues?: ReadonlyMap<string, RuntimeValue | null>;
  frames: readonly RuntimeFrame[];
  sources: readonly string[];
  sourceOrder: readonly number[];
  approximations: readonly ApproximationEvent[];
  compileStats: CompileStats | null;
  skippedFunctions: readonly SkippedFunctionDiagnostic[];
  execution: RuntimeExecutionSummary;
}

export interface RuntimeExecutionSummary {
  functions: readonly string[];
  builtins: readonly string[];
  specialCapabilities: readonly SpecialCapability[];
}

export type SpecialCapability =
  | "map"
  | "gfx"
  | "html"
  | "font"
  | "sprite"
  | "audio";

export interface RuntimeSpan {
  source: number;
  line: number;
  column: number;
  length: number;
}

export interface ApproximationEvent {
  builtin: string;
  reason: string;
  span: RuntimeSpan;
  count: bigint | number;
}

export interface RuntimeFrame {
  function: string;
  span: RuntimeSpan;
}

export function isUnlocatedSpan(span: Pick<RuntimeSpan, "line" | "column" | "length">): boolean {
  return span.line === 0 && span.column === 0 && span.length === 0;
}

export function mapSourceIndex(sourceOrder: readonly number[], source: number): number {
  const mapped = sourceOrder[source];
  return typeof mapped === "number" && Number.isSafeInteger(mapped) && mapped >= 0
    ? mapped
    : source;
}

export function mapCompileDiagnostics(
  diagnostics: readonly CompileDiagnostic[],
  sourceOrder: readonly number[],
): CompileDiagnostic[] {
  return diagnostics.map((diagnostic) => ({
    ...diagnostic,
    span: {
      ...diagnostic.span,
      source: isUnlocatedSpan(diagnostic.span)
        ? diagnostic.span.source
        : mapSourceIndex(sourceOrder, diagnostic.span.source),
    },
  }));
}

export function mapSkippedFunctionDiagnostics(
  skippedFunctions: readonly SkippedFunctionDiagnostic[],
  sourceOrder: readonly number[],
): SkippedFunctionDiagnostic[] {
  return skippedFunctions.map((skipped) => ({
    ...skipped,
    span: {
      ...skipped.span,
      source: isUnlocatedSpan(skipped.span)
        ? skipped.span.source
        : mapSourceIndex(sourceOrder, skipped.span.source),
    },
    diagnostics: mapCompileDiagnostics(skipped.diagnostics, sourceOrder),
  }));
}

export interface MouseInputSubmission {
  button: number;
  modifiers: bigint;
  mapColor: bigint;
  selectedText: string | null;
}

export interface InputSubmissionOptions {
  messageSkip?: boolean;
  beforeSubmit?: () => boolean | void | Promise<boolean | void>;
}

export interface RuntimeController {
  load(bundle: ProgramBundle): Promise<void>;
  start(): Promise<void>;
  submitInput(
    value: string,
    echo?: boolean,
    options?: InputSubmissionOptions,
  ): Promise<void>;
  inspect(targets?: readonly string[], page?: VariablePage): Promise<RuntimeInspection>;
  stop(): Promise<void>;
  dispose(): Promise<void>;
}

export type RuntimeState =
  | "idle"
  | "ready"
  | "running"
  | "waitingInput"
  | "waitingHost"
  | "paused"
  | "reloading"
  | "halted"
  | "exiting"
  | "faulted";

export class RuntimeCompileError extends Error {
  readonly diagnostics: readonly CompileDiagnostic[];

  constructor(
    diagnostics: readonly CompileDiagnostic[],
    sources: readonly ProgramSource[] = [],
    sourceOrder: readonly number[] = [],
  ) {
    const mappedDiagnostics = mapCompileDiagnostics(diagnostics, sourceOrder);
    super(
      mappedDiagnostics
        .map(({ code, message, span }) => {
          if (isUnlocatedSpan(span)) return `project [${code}] ${message}`;
          const source = sources[span.source]?.path ?? `source ${span.source}`;
          return `${source}:${span.line}:${span.column} [${code}] ${message}`;
        })
        .join("\n"),
    );
    this.name = "RuntimeCompileError";
    this.diagnostics = mappedDiagnostics;
  }
}

export function orderRuntimeSources(
  sources: readonly ProgramSource[],
): ProgramSource[] {
  return [...sources].sort((left, right) => {
    const layer = left.layer - right.layer;
    if (layer !== 0) return layer;
    const kind =
      Number(!left.path.toLowerCase().endsWith(".erh")) -
      Number(!right.path.toLowerCase().endsWith(".erh"));
    if (kind !== 0) return kind;
    return left.path < right.path ? -1 : left.path > right.path ? 1 : 0;
  });
}

export class RuntimeReloadError extends Error {
  readonly issues: readonly ReloadIssue[];

  constructor(message: string, issues: readonly ReloadIssue[]) {
    super(message);
    this.name = "RuntimeReloadError";
    this.issues = [...issues];
  }
}

export class RuntimeEvaluationError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly span: {
      source: number;
      line: number;
      column: number;
      length: number;
    },
  ) {
    super(`[${code}] ${message}`);
    this.name = "RuntimeEvaluationError";
  }
}
