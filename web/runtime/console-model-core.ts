import type { OutputOp, RuntimeValue } from "./protocol.js";
import { splitAutomaticChoices } from "./choice.js";
import { setConsoleChoiceIdentity } from "./console-choice-identity.js";
import { segmentsHtml } from "./console-html.js";
import { validateConsoleSnapshot } from "./console-snapshot.js";
import { displayCells } from "./console-metrics.js";
import { projectConsoleLineForOutput, projectConsoleLines, type ConsoleLayoutMeasure, type ConsoleWrapOptions } from "./console-layout.js";
import { MAX_CONSOLE_HISTORY_LINES, MAX_CONSOLE_HISTORY_NODES, MAX_CONSOLE_HISTORY_TEXT, MAX_CONSOLE_OPEN_NODES, MAX_CONSOLE_OPEN_TEXT, MAX_CONSOLE_SNAPSHOT_TEXT } from "./console-limits.js";
import type { ConsoleDivision, ConsoleImage, ConsoleLength, ConsoleLine, ConsoleSegment, ConsoleSnapshot, ConsoleRectangle, ConsoleTooltip } from "./console-types.js";

interface ConsoleDivisionState { division: ConsoleDivision; model: ConsoleModel; }
type OutputRule = (pattern: string, model: ConsoleModel) => string;
interface ConsoleHistoryCost { nodes: number; text: number; }
interface HtmlHistoryCache { rows: ConsoleLine[][]; remaining: number; version: number | undefined; }

export const consoleLinesState = Symbol("consoleLinesState");
export interface ConsoleLinesState {
  readonly owner: ConsoleModel;
  readonly epoch: number;
  readonly first: number;
  readonly committed: number;
  readonly open: boolean;
}

function sameTooltip(
  left: ConsoleTooltip | undefined,
  right: ConsoleTooltip | undefined,
): boolean {
  return left === right;
}

export class ConsoleModel {
  readonly #history: ConsoleLine[] = [];
  readonly #historyCosts: ConsoleHistoryCost[] = [];
  readonly #island: ConsoleModel | null;
  readonly #divisions = new Set<ConsoleDivisionState>();
  #columns = 80;
  #wrapOptions: ConsoleWrapOptions = {
    columns: 80,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
  };
  #expandRule?: (pattern: string) => string;
  #nextId = 1;
  #nextButtonGroup = 1;
  #buttonGroup: { id: number; value: RuntimeValue } | undefined;

  #open: ConsoleSegment[] = [];
  #redraw = true;
  #redrawForced = false;
  #color: number | undefined;
  #background: number | undefined;
  #buttonColor: number | undefined;
  #surfaceBackground: number | undefined;
  #font: string | undefined;
  #style = 0;
  #noBreak = false;
  #position: number | undefined;
  #tooltip: ConsoleTooltip | undefined;
  #alignment: ConsoleLine["alignment"] = "LEFT";
  #pendingChoices: ConsoleSegment[] = [];
  #pendingChoiceSet = new Set<ConsoleSegment>();
  #activeChoiceGeneration: string | null = null;
  #choicesClickable = false;
  #choiceInputContext: string | undefined;
  #temporaryLineId: number | null = null;
  #maxLog = 0;
  #historyNodes = 0;
  #historyText = 0;
  #openNodes = 0;
  #openText = 0;
  #displayText: string[] | null = null;
  #displayMeasureVersion: number | undefined;
  #htmlHistory: HtmlHistoryCache | null = null;
  #historyEpoch = 0;
  #historyFirst = 0;

  constructor(private readonly outputRule?: OutputRule, island = false) {
    this.#island = island ? null : new ConsoleModel(this.outputRule, true);
  }

  get redrawEnabled(): boolean {
    return this.#redraw;
  }

  get redrawForced(): boolean {
    return this.#redrawForced;
  }

  get lines(): readonly ConsoleLine[] {
    const lines = [...this.#history, ...(this.#open.length ? [this.line(this.#open.map((segment) => {
      const copy = { ...segment };
      setConsoleChoiceIdentity(copy, segment);
      return copy;
    }), 0)] : [])];
    Object.defineProperty(lines, consoleLinesState, {
      value: { owner: this, epoch: this.#historyEpoch, first: this.#historyFirst, committed: this.#history.length, open: this.#open.length > 0 },
    });
    return lines;
  }

  get islandLines(): readonly ConsoleLine[] {
    return this.#island?.lines ?? [];
  }

  get physicalLines(): readonly ConsoleLine[] {
    return projectConsoleLines(this.lines, this.physicalWrapOptions);
  }

  get committedLines(): readonly ConsoleLine[] {
    return [...this.#history];
  }

  get displayLines(): readonly ConsoleLine[] {
    return projectConsoleLines(this.#history, this.physicalWrapOptions);
  }

  get physicalWrapOptions(): ConsoleWrapOptions {
    const options = { ...this.#wrapOptions };
    if (options.measure) options.columnWidth = options.measure.columnWidth;
    return options;
  }

  displayLine(index: bigint | number): string {
    const numeric = typeof index === "bigint" ? Number(index) : index;
    if (!Number.isSafeInteger(numeric) || numeric < 0) return "";
    const version = this.#wrapOptions.measure?.version;
    if (!this.#displayText || this.#displayMeasureVersion !== version) {
      this.#displayText = projectConsoleLines(this.#history, this.physicalWrapOptions).map((line) => line.text);
      this.#displayMeasureVersion = version;
    }
    return this.#displayText[numeric] ?? "";
  }

  get activeChoiceGeneration(): string | null {
    return this.#activeChoiceGeneration;
  }

  get choicesClickable(): boolean {
    return this.#choicesClickable;
  }

  get surfaceBackground(): number | undefined {
    return this.#surfaceBackground;
  }

  snapshot(): ConsoleSnapshot {
    return structuredClone({
      version: 1,
      columns: this.#columns,
      maxLog: this.#maxLog,
      nextId: this.#nextId,
      history: this.#history,
      open: this.#open,
      redraw: this.#redraw,
      style: this.#style,
      noBreak: this.#noBreak,
      alignment: this.#alignment,
      pendingChoices: this.#pendingChoices,
      activeChoiceGeneration: this.#activeChoiceGeneration,
      choicesClickable: this.#choicesClickable,
      ...(this.#choiceInputContext === undefined ? {} : { choiceInputContext: this.#choiceInputContext }),
      temporaryLineId: this.#temporaryLineId,
      island: this.#island?.snapshot() ?? null,
      nextButtonGroup: this.#nextButtonGroup,
      ...(this.#buttonGroup === undefined ? {} : { buttonGroup: this.#buttonGroup }),
      ...(this.#color === undefined ? {} : { color: this.#color }),
      ...(this.#background === undefined ? {} : { background: this.#background }),
      ...(this.#buttonColor === undefined ? {} : { buttonColor: this.#buttonColor }),
      ...(this.#surfaceBackground === undefined
        ? {}
        : { surfaceBackground: this.#surfaceBackground }),
      ...(this.#font === undefined ? {} : { font: this.#font }),
      ...(this.#position === undefined ? {} : { position: this.#position }),
      ...(this.#tooltip === undefined ? {} : { tooltip: this.#tooltip }),
    });
  }

  restore(snapshot: ConsoleSnapshot): void {
    validateConsoleSnapshot(snapshot);
    const restored = structuredClone(snapshot);
    this.reset();
    this.#columns = restored.columns;
    this.#maxLog = restored.maxLog;
    this.#wrapOptions = { ...this.#wrapOptions, columns: restored.columns };
    if (this.#maxLog > 0) this.#wrapOptions.maxRows = this.#maxLog;
    else delete this.#wrapOptions.maxRows;
    this.#nextId = restored.nextId;
    for (const line of restored.history) this.pushHistory(line);
    this.#open = restored.open;
    this.rebuildOpenCost();
    this.limitOpen();
    this.#buttonGroup = restored.buttonGroup;
    this.#nextButtonGroup = restored.nextButtonGroup;
    for (const segment of [...nestedConsoleSegmentsFromSegments(this.#open), ...nestedConsoleSegments(this.#history)]) {
      this.#nextButtonGroup = Math.max(this.#nextButtonGroup, (segment.buttonGroup ?? 0) + 1);
      // A restored VM can issue historical generation numbers again.
      if (segment.inputGeneration !== undefined && segment.inputGeneration !== restored.activeChoiceGeneration) {
        segment.inputGeneration = "0";
      }
    }
    this.#nextButtonGroup = Math.max(this.#nextButtonGroup, (this.#buttonGroup?.id ?? 0) + 1);
    this.#redraw = restored.redraw;
    this.#redrawForced = false;
    this.#color = restored.color;
    this.#background = restored.background;
    this.#buttonColor = restored.buttonColor;
    this.#surfaceBackground = restored.surfaceBackground;
    this.#font = restored.font;
    this.#style = restored.style;
    this.#noBreak = restored.noBreak;
    this.#position = restored.position;
    this.#tooltip = restored.tooltip;
    this.#alignment = restored.alignment;
    this.#activeChoiceGeneration = restored.activeChoiceGeneration;
    this.#choicesClickable = restored.choicesClickable;
    this.#choiceInputContext = restored.choiceInputContext;
    this.#temporaryLineId = restored.temporaryLineId;
    this.#pendingChoices = [
      ...this.#open,
      ...this.#history.flatMap((line) => line.segments),
    ].filter((segment) => segment.input !== undefined && segment.inputGeneration === undefined);
    this.#pendingChoiceSet = new Set(this.#pendingChoices);
    if (
      this.#temporaryLineId !== null &&
      !this.#history.some(({ id }) => id === this.#temporaryLineId)
    ) {
      this.#temporaryLineId = null;
    }
    if (this.#island && restored.island) this.#island.restore(restored.island);
    this.restoreDivisionModels(this.#history.flatMap((line) => line.segments));
    this.restoreDivisionModels(this.#open);
  }

  htmlLine(index: number): string {
    if (!Number.isSafeInteger(index) || index < 0) return "";
    const rows = this.htmlLineRows(index);
    if (!rows.length) return "";
    const html = rows.map((row) => segmentsHtml(row.segments)).join("<br>");
    return `<p align='${rows[0]!.alignment.toLowerCase()}'><nobr>${html}</nobr></p>`;
  }

  popPrintingHtml(): string {
    if (!this.#open.length) return "";
    const open = this.#open;
    const choices = this.#pendingChoices.slice();
    const nextButtonGroup = this.#nextButtonGroup;
    const nodes = this.#openNodes;
    const text = this.#openText;
    try {
      this.finalizeAutomaticChoices(false);
      const html = wrappedLineHtml(this.line(this.#open, 0), this.physicalWrapOptions);
      this.discardPending(this.#open);
      this.clearOpen();
      return html;
    } catch (error) {
      this.#open = open;
      this.#pendingChoices = choices;
      this.#pendingChoiceSet = new Set(choices);
      this.#nextButtonGroup = nextButtonGroup;
      this.#openNodes = nodes;
      this.#openText = text;
      throw error;
    }
  }

  logText(): string {
    return this.lines.map((line) => line.text).join("\r\n") + "\r\n";
  }

  displayLogText(): string {
    return this.projectLogText(this.lines);
  }

  committedDisplayLogText(): string {
    return this.projectLogText(this.#history);
  }

  private projectLogText(history: readonly ConsoleLine[]): string {
    const maxRows = this.#maxLog > 0 ? Math.min(this.#maxLog, 20_000) : undefined;
    const options = withoutMaxRows(this.physicalWrapOptions);
    if (maxRows !== undefined) options.maxRows = maxRows;
    const lines = projectConsoleLines(history, options);
    return lines.length ? `${lines.map((line) => line.text).join("\r\n")}\r\n` : "";
  }

  private htmlLineRows(index: number): ConsoleLine[] {
    const version = this.#wrapOptions.measure?.version;
    if (!this.#htmlHistory || this.#htmlHistory.version !== version) {
      this.#htmlHistory = {
        rows: [],
        remaining: this.#maxLog > 0 ? Math.min(this.#maxLog, 20_000) : 20_000,
        version,
      };
    }
    const cache = this.#htmlHistory;
    while (cache.rows.length <= index && cache.remaining > 0) {
      const line = this.#history[this.#history.length - 1 - cache.rows.length];
      if (!line) break;
      const rows = projectConsoleLines([line], withoutMaxRows(this.physicalWrapOptions));
      const visible = rows.slice(-cache.remaining);
      cache.rows.push(visible);
      cache.remaining -= visible.length;
    }
    return cache.rows[index] ?? [];
  }

  systemLine(text: string): void {
    this.singleLine(text);
  }

  updateLastSingleLine(id: number, text: string): boolean {
    const line = this.#history.at(-1);
    const segment = line?.segments[0];
    if (!line || line.id !== id || !line.single || line.segments.length !== 1 ||
      !segment || segment.input !== undefined || segment.image || segment.space ||
      segment.rectangle || segment.division || line.text === text) return false;
    this.removeHistory(this.#history.length - 1, 1);
    this.pushHistory({ ...line, text, segments: [{ ...segment, text }] });
    return true;
  }

  setColumns(columns: number): void {
    if (!Number.isSafeInteger(columns) || columns <= 0) return;
    if (columns === this.#columns) return;
    this.#displayText = null;
    this.#htmlHistory = null;
    this.#columns = columns;
    this.#wrapOptions = { ...this.#wrapOptions, columns };
    this.forEachChildModel((model) => model.setColumns(columns));
  }

  setWrapOptions(
    buttonWrap: boolean,
    compatiLinefeedAs1739: boolean,
    maxLog?: number,
  ): void {
    if (maxLog !== undefined && (!Number.isSafeInteger(maxLog) || maxLog < 0)) return;
    if (buttonWrap === this.#wrapOptions.buttonWrap &&
      compatiLinefeedAs1739 === this.#wrapOptions.compatiLinefeedAs1739 &&
      (maxLog === undefined || maxLog === this.#maxLog)) return;
    this.#displayText = null;
    this.#htmlHistory = null;
    if (maxLog !== undefined) {
      this.#maxLog = maxLog;
      this.trimHistory();
    }
    const wrapOptions = {
      ...this.#wrapOptions,
      buttonWrap,
      compatiLinefeedAs1739,
    };
    if (maxLog !== undefined) {
      if (maxLog > 0) wrapOptions.maxRows = maxLog;
      else delete wrapOptions.maxRows;
    }
    this.#wrapOptions = wrapOptions;
    this.forEachChildModel((model) => model.setWrapOptions(buttonWrap, compatiLinefeedAs1739, this.#maxLog));
  }

  setLayoutMeasure(measure: ConsoleLayoutMeasure | null): void {
    this.#displayText = null;
    this.#htmlHistory = null;
    const {
      columnWidth: _columnWidth,
      measureSegment: _measureSegment,
      measure: _measure,
      ...base
    } = this.#wrapOptions;
    this.#wrapOptions = measure
      ? { ...base, columnWidth: measure.columnWidth, measureSegment: measure.measureSegment, measure }
      : base;
    this.forEachChildModel((model) => model.setLayoutMeasure(measure));
  }

  setRuleExpander(expandRule: (pattern: string) => string): void {
    this.#expandRule = expandRule;
    this.forEachChildModel((model) => model.setRuleExpander(expandRule));
  }

  expandRule(pattern: string): string {
    if (this.#expandRule) return this.#expandRule(pattern);
    const cells = displayCells(pattern);
    if (cells <= 0) return "";
    const repeats = Math.ceil(this.#columns / cells);

    let result = "";
    let width = 0;
    for (const character of pattern.repeat(repeats + 1)) {
      const next = width + displayCells(character);
      if (next > this.#columns) break;
      result += character;
      width = next;
    }
    return result;
  }

  apply(ops: readonly OutputOp[], redraw?: () => void, redrawMode?: (enabled: boolean, checkpoint: boolean) => void): boolean {
    let force = false;
    let pendingColumn: ConsoleSegment["column"];
    for (const op of ops) {
      const column = pendingColumn;
      pendingColumn = undefined;
      switch (op.op) {
        case "column":
          pendingColumn = op;
          break;
        case "text":
          if (column) this.append(op.text, undefined, false, column);
          else this.appendMultiline(op.text);
          break;
        case "plainText":
          this.append(op.text, undefined, true);
          break;
        case "debugText":
        case "debugNewline":
        case "debugClear":
          break;
        case "singleLine":
          this.singleLine(op.text);
          break;
        case "newline":
          this.commit();
          break;
        case "clear":
          this.clear(op.lines);
          break;
        case "breakButton":
          this.finalizeChoiceTree();
          this.breakChoices();
          break;
        case "redraw": {
          const enabled = (op.mode & 1) !== 0;
          const forced = (op.mode & 2) !== 0;
          const checkpoint = forced || (this.#redraw && !enabled);
          if (this.#redraw && !enabled && !forced) redraw?.();
          this.#redraw = enabled;
          if (forced) redraw?.();
          redrawMode?.(enabled, checkpoint);
          force ||= forced;
          break;
        }
        case "color":
          this.#color = op.rgb ?? undefined;
          break;
        case "background":
          this.#background = op.rgb ?? undefined;
          break;
        case "buttonColor":
          this.#buttonColor = op.rgb ?? undefined;
          break;
        case "surfaceBackground":
          this.#surfaceBackground = op.rgb;
          break;
        case "rule": {
          const pattern = op.pattern ?? "-";
          const style = this.#style;
          this.#style = 0;
          this.append(this.outputRule?.(pattern, this) ?? this.expandRule(pattern));
          this.#style = style;
          this.commit();
          break;
        }
        case "button":
          this.append(op.label, op.value, false, column);
          break;
        case "buttonGroup":
          this.#buttonGroup = op.value === null ? undefined : { id: this.#nextButtonGroup++, value: op.value };
          break;
        case "reuse":
          this.reuse(op.text);
          break;
        case "font":
          this.#font = op.name ?? undefined;
          break;
        case "style":
          this.#style = op.bits;
          break;
        case "alignment":
          this.#alignment = op.value;
          break;
        case "noBreak":
          this.#noBreak = op.enabled;
          break;
        case "position":
          this.#position = op.x ?? undefined;
          break;
        case "image":
          this.appendImage(
            {
              source: op.source,
              ...(op.buttonSource === null ? {} : { buttonSource: op.buttonSource }),
              ...(op.mappingSource === null ? {} : { mappingSource: op.mappingSource }),
              height: op.height,
              heightPx: op.heightPx,
              width: op.width,
              widthPx: op.widthPx,
              y: op.y,
              yPx: op.yPx,
            },
            op.alt,
            op.value ?? undefined,
          );
          break;
        case "space":
          this.appendSpace(op.width, op.widthPx);
          break;
        case "rectangle":
          this.appendRectangle(
            {
              x: { value: op.x, pixels: op.xPx },
              y: { value: op.y, pixels: op.yPx },
              width: { value: op.width, pixels: op.widthPx },
              height: { value: op.height, pixels: op.heightPx },
              color: op.color,
              buttonColor: op.buttonColor,
            },
            op.alt,
            op.value ?? undefined,
          );
          break;
        case "division":
          this.appendDivision(op);
          break;
        case "htmlIsland":
          if (this.#island) {
            this.#island.apply(op.ops);
            this.#island.commitOpen();
            if (this.#island.redrawForced) {
              force = true;
              redraw?.();
            }
          }
          break;
        case "htmlIslandClear":
          this.#island?.reset();
          break;
        case "tooltip":
          this.#tooltip =
            op.content === null
              ? undefined
              : {
                  content: op.content,
                  image: op.image,
                  custom: op.custom,
                  foreground: op.foreground,
                  background: op.background,
                  delay: op.delay,
                  duration: op.duration,
                  font: op.font,
                  fontSize: Number(op.fontSize),
                  format: op.format,
                };
          break;
      }
    }
    this.#redrawForced = force;
    return force || this.#redraw;
  }

  reset(): void {
    this.#historyEpoch += 1;
    this.#historyFirst = 0;
    this.#displayText = null;
    this.#htmlHistory = null;
    this.#history.length = 0;
    this.#historyCosts.length = 0;

    this.#historyNodes = 0;
    this.#historyText = 0;
    this.clearOpen();
    this.#redraw = true;
    this.#redrawForced = false;
    this.#buttonGroup = undefined;
    this.#nextButtonGroup = 1;
    this.#color = undefined;
    this.#background = undefined;
    this.#buttonColor = undefined;
    this.#surfaceBackground = undefined;
    this.#font = undefined;
    this.#style = 0;
    this.#noBreak = false;
    this.#position = undefined;
    this.#tooltip = undefined;
    this.#alignment = "LEFT";
    this.#pendingChoices = [];
    this.#pendingChoiceSet.clear();
    this.#activeChoiceGeneration = null;
    this.#choicesClickable = false;
    this.#choiceInputContext = undefined;
    this.#temporaryLineId = null;
    this.#divisions.clear();
    this.#island?.reset();
  }

  activateChoices(generation: bigint | number, clickable: boolean, context?: string): void {
    this.finalizeChoiceTree();
    const rebind = context !== undefined && context === this.#choiceInputContext &&
      this.#activeChoiceGeneration !== null && !this.hasPendingChoices();
    if (rebind) {
      this.rebindActiveChoices(generation, clickable, context);
      return;
    }
    this.activatePendingChoices(generation, clickable, context);
  }

  private activatePendingChoices(generation: bigint | number, clickable: boolean, context?: string): void {
    if (this.#pendingChoices.length || this.#divisions.size) this.#historyEpoch += 1;
    const key = String(generation);
    for (const segment of this.#pendingChoices) segment.inputGeneration = key;
    this.#pendingChoices = [];
    this.#pendingChoiceSet.clear();
    this.#activeChoiceGeneration = key;
    this.#choicesClickable = clickable;
    this.#choiceInputContext = context;
    this.forEachChildModel((model) => model.activatePendingChoices(generation, clickable, context));
  }

  rebindActiveChoices(generation: bigint | number, clickable: boolean, context = this.#choiceInputContext): void {
    const previous = this.#activeChoiceGeneration;
    if (previous === null) return;
    let changed = this.#divisions.size > 0;
    const key = String(generation);
    for (const segment of nestedConsoleSegments(this.#history)) {
      if (segment.input !== undefined && segment.inputGeneration === previous) {
        segment.inputGeneration = key;
        changed = true;
      }
    }
    if (changed) this.#historyEpoch += 1;
    for (const segment of nestedConsoleSegmentsFromSegments(this.#open)) {
      if (segment.input !== undefined && segment.inputGeneration === previous) {
        segment.inputGeneration = key;
      }
    }
    for (const segment of this.#pendingChoices) {
      if (segment.input !== undefined && (segment.inputGeneration === undefined || segment.inputGeneration === previous)) {
        segment.inputGeneration = key;
      }
    }
    this.#activeChoiceGeneration = key;
    this.#choicesClickable = clickable;
    this.#choiceInputContext = context;
    this.forEachChildModel((model) => model.rebindActiveChoices(generation, clickable, context));
  }

  deactivateChoices(): void {
    this.#choiceInputContext = undefined;
    this.#activeChoiceGeneration = null;
    this.#choicesClickable = false;
    this.forEachChildModel((model) => model.deactivateChoices());
  }

  suspendChoices(): void {
    this.#choicesClickable = false;
    this.forEachChildModel((model) => model.suspendChoices());
  }

  private hasPendingChoices(): boolean {
    return this.#pendingChoices.length > 0 || Boolean(this.#island?.hasPendingChoices()) ||
      [...this.#divisions].some(({ model }) => model.hasPendingChoices());
  }

  private forEachChildModel(action: (model: ConsoleModel) => void): void {
    if (this.#island) action(this.#island);
    for (const division of this.#divisions) action(division.model);
  }

  private finalizeChoiceTree(): void {
    this.finalizeAutomaticChoices();
    this.forEachChildModel((model) => model.finalizeChoiceTree());
  }

  private breakChoices(): void {
    this.#historyEpoch += 1;
    this.#activeChoiceGeneration = null;
    this.#choiceInputContext = undefined;
    this.#choicesClickable = false;
    // Generation 0 is never issued by the VM.
    for (const segment of this.#pendingChoices) segment.inputGeneration = "0";
    this.#pendingChoices = [];
    this.#pendingChoiceSet.clear();
    this.forEachChildModel((model) => model.breakChoices());
  }

  private commitOpen(): void {
    if (this.#open.length) this.commit();
  }

  private commit(): void {
    this.removeTemporary();
    this.finalizeAutomaticChoices();
    if (!this.#open.length) this.appendOpenSegment({ text: " " });
    this.pushHistory(this.line(this.#open));
    this.clearOpen();
  }

  private singleLine(text: string): void {
    if (!text) return;
    if (this.#open.length) this.commit();
    this.removeTemporary();
    this.append(text);
    this.finalizeAutomaticChoices();
    this.pushHistory(this.line(this.#open, this.#nextId++, true));
    this.clearOpen();
  }

  private clear(count: number): void {
    const removed = this.removeHistory(
      Math.max(0, this.#history.length - Math.max(0, count)),
    );
    this.discardPending(removed.flatMap((line) => line.segments));
    if (
      this.#temporaryLineId !== null &&
      !this.#history.some((line) => line.id === this.#temporaryLineId)
    ) {
      this.#temporaryLineId = null;
    }
  }

  private append(text: string, input?: RuntimeValue, plain = false, column?: ConsoleSegment["column"]): void {
    input ??= this.#buttonGroup?.value;
    const last = this.#open.at(-1);
    if (
      last && !last.column && !column &&
      input === undefined &&
      last.input === undefined &&
      last.plain === plain &&
      last.color === this.#color &&
      last.background === this.#background &&
      last.buttonColor === this.#buttonColor &&
      last.font === this.#font &&
      last.style === this.#style &&
      (last.noBreak ?? false) === this.#noBreak &&
      last.position === this.#position &&
      sameTooltip(last.tooltip, this.#tooltip)
    ) {
      const available = MAX_CONSOLE_OPEN_TEXT - this.#openText;
      if (available <= 0) return;
      const value = text.slice(0, available);
      last.text += value;
      this.#openText += value.length;
    } else {
      const available = MAX_CONSOLE_OPEN_TEXT - this.#openText;
      if (available <= 0) return;
      text = text.slice(0, available);
      const segment: ConsoleSegment = {
        text,
        ...(column && { column }),
        ...(this.#color === undefined ? {} : { color: this.#color }),
        ...(this.#background === undefined ? {} : { background: this.#background }),
        ...(this.#buttonColor === undefined ? {} : { buttonColor: this.#buttonColor }),
        ...(this.#font === undefined ? {} : { font: this.#font }),
        ...(this.#style === 0 ? {} : { style: this.#style }),
        ...(this.#noBreak ? { noBreak: true } : {}),
        ...(this.#position === undefined ? {} : { position: this.#position }),
        ...(this.#tooltip === undefined ? {} : { tooltip: this.#tooltip }),
        ...(input === undefined ? {} : { input }),
        ...(this.#buttonGroup === undefined ? {} : { buttonGroup: this.#buttonGroup.id }),
        ...(plain ? { plain: true } : {}),
      };
      if (!this.appendOpenSegment(segment)) return;
      if (input !== undefined) this.addPendingChoice(segment);
    }
  }

  private appendMultiline(text: string): void {
    let start = 0;
    for (let end = text.indexOf("\n"); end !== -1; end = text.indexOf("\n", start)) {
      if (end > start) this.append(text.slice(start, end));
      this.commit();
      start = end + 1;
    }
    if (start < text.length) this.append(text.slice(start));
  }

  private appendImage(image: ConsoleImage, alt: string, input?: RuntimeValue): void {
    input ??= this.#buttonGroup?.value;
    const segment: ConsoleSegment = {
      text: alt,
      image,
      ...(this.#noBreak ? { noBreak: true } : {}),
      ...(this.#position === undefined ? {} : { position: this.#position }),
      ...(this.#tooltip === undefined ? {} : { tooltip: this.#tooltip }),
      ...(input === undefined ? {} : { input }),
      ...(this.#buttonGroup === undefined ? {} : { buttonGroup: this.#buttonGroup.id }),
    };
    if (!this.appendOpenSegment(segment)) return;
    if (input !== undefined) this.addPendingChoice(segment);
  }

  private appendSpace(value: number, pixels: boolean): void {
    const segment: ConsoleSegment = {
      text: "",
      space: { value, pixels },
      ...(this.#noBreak ? { noBreak: true } : {}),
      ...(this.#position === undefined ? {} : { position: this.#position }),
      ...(this.#tooltip === undefined ? {} : { tooltip: this.#tooltip }),
      ...(this.#buttonGroup === undefined ? {} : { input: this.#buttonGroup.value, buttonGroup: this.#buttonGroup.id }),
    };
    if (!this.appendOpenSegment(segment)) return;
    if (segment.input !== undefined) this.addPendingChoice(segment);
  }

  private appendRectangle(
    rectangle: ConsoleRectangle,
    alt: string,
    input?: RuntimeValue,
  ): void {
    input ??= this.#buttonGroup?.value;
    const segment: ConsoleSegment = {
      text: alt,
      rectangle,
      ...(this.#noBreak ? { noBreak: true } : {}),
      ...(this.#position === undefined ? {} : { position: this.#position }),
      ...(this.#tooltip === undefined ? {} : { tooltip: this.#tooltip }),
      ...(input === undefined ? {} : { input }),
      ...(this.#buttonGroup === undefined ? {} : { buttonGroup: this.#buttonGroup.id }),
    };
    if (!this.appendOpenSegment(segment)) return;
    if (input !== undefined) this.addPendingChoice(segment);
  }


  private appendDivision(op: Extract<OutputOp, { op: "division" }>): void {
    const model = new ConsoleModel(this.outputRule, true);
    model.setColumns(this.#columns);
    model.setWrapOptions(this.#wrapOptions.buttonWrap, this.#wrapOptions.compatiLinefeedAs1739, this.#maxLog);
    model.apply(op.ops);
    model.commitOpen();
    const lengths = (values: readonly number[], pixels: readonly boolean[]): ConsoleLength[] =>
      values.map((value, index) => ({ value, pixels: pixels[index] ?? false }));
    const division: ConsoleDivision = {
      x: { value: op.x, pixels: op.xPx },
      y: { value: op.y, pixels: op.yPx },
      width: { value: op.width, pixels: op.widthPx },
      height: { value: op.height, pixels: op.heightPx },
      depth: op.depth,
      ...(op.color === null ? {} : { color: op.color }),
      relative: op.relative,
      margin: lengths(op.margin, op.marginPx),
      padding: lengths(op.padding, op.paddingPx),
      border: lengths(op.border, op.borderPx),
      radius: lengths(op.radius, op.radiusPx),
      borderColors: op.borderColors.map((color) => color ?? undefined),
      head: op.head,
      lines: model.lines,
    };
    const segment: ConsoleSegment = {
      text: model.lines.map((line) => line.text).join("\n"),
      division,
      ...(this.#noBreak ? { noBreak: true } : {}),
      ...(this.#position === undefined ? {} : { position: this.#position }),
    };
    if (this.appendOpenSegment(segment)) this.#divisions.add({ division, model });
  }

  private reuse(text: string): void {
    if (!text) return;
    if (this.#open.length) this.commit();
    this.discardPending(this.#open);
    this.clearOpen();
    this.removeTemporary();
    this.append(text);
    this.finalizeAutomaticChoices();
    const line = this.line(this.#open, this.#nextId++, true, true);
    this.#temporaryLineId = line.id;
    this.pushHistory(line);
    this.clearOpen();
  }

  private removeTemporary(): void {
    if (this.#temporaryLineId === null) return;
    const index = this.#history.findIndex((line) => line.id === this.#temporaryLineId);
    if (index >= 0) {
      const [removed] = this.removeHistory(index, 1);
      if (removed) this.discardPending(removed.segments);
    }
    this.#temporaryLineId = null;
  }

  private discardPending(segments: readonly ConsoleSegment[]): void {
    if (this.#pendingChoices.length && segments.some((segment) => this.#pendingChoiceSet.has(segment))) {
      const removed = new Set(segments);
      this.#pendingChoices = this.#pendingChoices.filter((segment) => !removed.has(segment));
      for (const segment of removed) this.#pendingChoiceSet.delete(segment);
    }
    if (!this.#divisions.size) return;
    const divisions = new Set(
      segments.flatMap((segment) => (segment.division ? [segment.division] : [])),
    );
    for (const state of this.#divisions) {
      if (divisions.has(state.division)) this.#divisions.delete(state);
    }
  }

  private restoreDivisionModels(segments: readonly ConsoleSegment[]): void {
    for (const segment of segments) {
      const division = segment.division;
      if (!division) continue;
      const model = new ConsoleModel(this.outputRule, true);
      model.#maxLog = this.#maxLog;
      model.#columns = this.#columns;
      model.#wrapOptions = { ...this.#wrapOptions };
      for (const line of division.lines) model.pushHistory(line);
      model.#pendingChoices = division.lines
        .flatMap((line) => line.segments)
        .filter(
          (child) =>
            child.input !== undefined && child.inputGeneration === undefined,
        );
      model.#pendingChoiceSet = new Set(model.#pendingChoices);
      model.#activeChoiceGeneration = this.#activeChoiceGeneration;
      model.#choicesClickable = this.#choicesClickable;
      model.#choiceInputContext = this.#choiceInputContext;
      model.restoreDivisionModels(
        division.lines.flatMap((line) => line.segments),
      );
      this.#divisions.add({ division, model });
    }
  }

  private pushHistory(line: ConsoleLine): void {
    this.#displayText = null;
    this.#htmlHistory = null;
    const cost = consoleLineCost(line);
    this.#history.push(line);
    this.#historyCosts.push(cost);
    this.#historyNodes += cost.nodes;
    this.#historyText += cost.text;
    while (
      this.#history.length > 0 &&
      (this.#history.length > this.historyLineLimit() ||
        this.#historyNodes > MAX_CONSOLE_HISTORY_NODES ||
        this.#historyText > MAX_CONSOLE_HISTORY_TEXT)
    ) {
      const [removed] = this.removeHistory(0, 1);
      if (removed) this.discardPending(removed.segments);
    }
    if (
      this.#temporaryLineId !== null &&
      !this.#history.some(({ id }) => id === this.#temporaryLineId)
    ) {
      this.#temporaryLineId = null;
    }
  }

  private historyLineLimit(): number {
    return this.#maxLog > 0
      ? Math.min(this.#maxLog, MAX_CONSOLE_HISTORY_LINES)
      : MAX_CONSOLE_HISTORY_LINES;
  }

  private trimHistory(): void {
    const excess = this.#history.length - this.historyLineLimit();
    if (excess <= 0) return;
    this.discardPending(this.removeHistory(0, excess).flatMap((line) => line.segments));
  }

  private appendOpenSegment(segment: ConsoleSegment): boolean {
    const cost = consoleSegmentCost(segment);
    if (
      this.#openNodes + cost.nodes > MAX_CONSOLE_OPEN_NODES ||
      this.#openText + cost.text > MAX_CONSOLE_OPEN_TEXT
    ) return false;
    this.#open.push(segment);
    this.#openNodes += cost.nodes;
    this.#openText += cost.text;
    return true;
  }

  private rebuildOpenCost(): void {
    const cost = consoleLineCost(this.line(this.#open, 0));
    this.#openNodes = Math.max(0, cost.nodes - 1);
    this.#openText = Math.max(0, cost.text - this.#open.map((segment) => segment.text).join("").length);
  }

  private limitOpen(): void {
    while (this.#open.length > 0 && this.#openNodes > MAX_CONSOLE_OPEN_NODES) {
      const [removed] = this.#open.splice(0, 1);
      if (!removed) break;
      this.discardPending([removed]);
      this.rebuildOpenCost();
    }
    while (this.#open.length > 0 && this.#openText > MAX_CONSOLE_OPEN_TEXT) {
      const first = this.#open[0];
      if (!first) break;
      const excess = this.#openText - MAX_CONSOLE_OPEN_TEXT;
      if (first.division || first.image || first.rectangle || first.space || first.text.length <= excess) {
        this.#open.shift();
        this.discardPending([first]);
      } else {
        this.discardPending([first]);
        this.#open[0] = { ...first, text: first.text.slice(excess) };
      }
      this.rebuildOpenCost();
    }
  }

  private clearOpen(): void {
    this.#open = [];
    this.#openNodes = 0;
    this.#openText = 0;
  }

  private removeHistory(start: number, count?: number): ConsoleLine[] {
    if (start >= this.#history.length || count === 0) return [];
    this.#displayText = null;
    this.#htmlHistory = null;
    const removed = count === undefined
      ? this.#history.splice(start)
      : this.#history.splice(start, count);
    const costs = count === undefined
      ? this.#historyCosts.splice(start)
      : this.#historyCosts.splice(start, count);
    if (start === 0) this.#historyFirst += removed.length;
    else this.#historyEpoch += 1;
    for (const cost of costs) {
      this.#historyNodes -= cost.nodes;
      this.#historyText -= cost.text;
    }
    return removed;
  }

  private finalizeAutomaticChoices(trim = true): void {
    const result: ConsoleSegment[] = [];
    const append = (segment: ConsoleSegment): void => {
      if (!trim && result.length >= MAX_CONSOLE_OPEN_NODES) throw new Error("printing buffer exceeds the HTML node limit");
      result.push(segment);
    };
    let run: ConsoleSegment[] = [];
    const flush = (): void => {
      if (!run.length) return;
      const text = run.map((segment) => segment.text).join("");
      let offset = 0;
      const parts = text.includes("[") && !tooManyChoiceMarkers(text)
        ? splitAutomaticChoices(text)
        : [{ text }];
      let segmentIndex = 0;
      let segmentOffset = 0;
      for (const part of parts) {
        const end = offset + part.text.length;
        const group = part.input === undefined ? undefined : this.#nextButtonGroup++;
        while (segmentIndex < run.length) {
          const segment = run[segmentIndex]!;
          const nextOffset = segmentOffset + segment.text.length;
          if (nextOffset <= offset) {
            segmentOffset = nextOffset;
            segmentIndex += 1;
            continue;
          }
          const from = Math.max(offset, segmentOffset);
          const to = Math.min(end, nextOffset);
          if (from < to) {
            const { column, ...original } = segment;
            append({
              ...original,
              ...(column && from === segmentOffset && { column }),
              text: segment.text.slice(from - segmentOffset, to - segmentOffset),
              ...(part.input === undefined
                ? {}
                : { input: { type: "int", value: part.input } }),
              ...(group === undefined ? {} : { buttonGroup: group }),
            });
          }
          if (nextOffset > end) break;
          segmentOffset = nextOffset;
          segmentIndex += 1;
        }
        offset = end;
      }
      run = [];
    };
    for (const segment of this.#open) {
      if (
        segment.input !== undefined ||
        segment.plain ||
        segment.image ||
        segment.space ||
        segment.rectangle ||
        segment.division
      ) {
        flush();
        append(segment);

      } else {
        run.push(segment);
      }
    }
    flush();
    this.#open = result;
    this.rebuildOpenCost();
    if (trim) this.limitOpen();
    for (const segment of this.#open) {
      if (
        segment.input !== undefined &&
        segment.inputGeneration === undefined &&
        !this.#pendingChoiceSet.has(segment)
      ) {
        this.addPendingChoice(segment);
      }
    }
  }

  private addPendingChoice(segment: ConsoleSegment): void {
    if (this.#pendingChoiceSet.has(segment)) return;
    this.#pendingChoices.push(segment);
    this.#pendingChoiceSet.add(segment);
  }

  private line(
    segments: readonly ConsoleSegment[],
    id = this.#nextId++,
    single = false,
    transient = false,
  ): ConsoleLine {
    return {
      id,
      text: segments.map((segment) => segment.text).join(""),
      segments,
      alignment: this.#alignment,
      noBreak: segments.some((segment) => segment.noBreak === true),
      single,
      transient,
    };
  }
}

function wrappedLineHtml(
  line: ConsoleLine,
  options: ConsoleWrapOptions,
): string {
  const chunks: string[] = [];
  let parts: string[] = [];
  let length = 0;
  let count = 0;
  let exceeded = false;
  const append = (row: ConsoleLine): void => {
    if (exceeded) return;
    const part = segmentsHtml(row.segments);
    length += part.length + (count ? 4 : 0);
    if (length > MAX_CONSOLE_SNAPSHOT_TEXT) {
      exceeded = true;
      chunks.length = 0;
      parts = [];
      return;
    }
    parts.push(part);
    count += 1;
    if (parts.length === 256) {
      chunks.push(parts.join("<br>"));
      parts = [];
    }
  };
  const fallback = projectConsoleLineForOutput(line, withoutMaxRows(options), append);
  if (fallback.length) {
    chunks.length = 0;
    parts = [];
    length = 0;
    count = 0;
    exceeded = false;
    for (const row of fallback) append(row);
  }
  if (exceeded) throw new Error("printing buffer exceeds the HTML size limit");
  if (parts.length) chunks.push(parts.join("<br>"));
  return chunks.join("<br>");
}

function withoutMaxRows(options: ConsoleWrapOptions): ConsoleWrapOptions {
  const { maxRows: _maxRows, ...base } = options;
  return base;
}


function consoleLineCost(line: ConsoleLine): ConsoleHistoryCost {
  let nodes = 1;
  let text = line.text.length;
  for (const segment of line.segments) {
    const cost = consoleSegmentCost(segment);
    nodes += cost.nodes;
    text += cost.text;
  }
  return { nodes, text };
}

function consoleSegmentCost(segment: ConsoleSegment): ConsoleHistoryCost {
  let nodes = 1;
  let text = segment.text.length +
    (segment.font?.length ?? 0) +
    (segment.input?.type === "string" ? segment.input.value.length : 0) +
    (segment.image?.source.length ?? 0) +
    (segment.image?.buttonSource?.length ?? 0) +
    (segment.image?.mappingSource?.length ?? 0) +
    (segment.tooltip?.content.length ?? 0) +
    (segment.tooltip?.font.length ?? 0) +
    (segment.division?.head.length ?? 0);
  for (const child of segment.division?.lines ?? []) {
    const cost = consoleLineCost(child);
    nodes += cost.nodes;
    text += cost.text;
  }
  return { nodes, text };
}

function tooManyChoiceMarkers(text: string): boolean {
  let count = 0;
  for (let offset = text.indexOf("["); offset >= 0; offset = text.indexOf("[", offset + 1)) {
    count += 1;
    if (count > MAX_CONSOLE_OPEN_NODES) return true;
  }
  return false;
}

function nestedConsoleSegments(lines: readonly ConsoleLine[]): ConsoleSegment[] {
  return nestedConsoleSegmentsFromSegments(lines.flatMap((line) => line.segments));
}

function nestedConsoleSegmentsFromSegments(segments: readonly ConsoleSegment[]): ConsoleSegment[] {
  const result: ConsoleSegment[] = [];
  for (const segment of segments) {
    result.push(segment);
    if (segment.division) result.push(...nestedConsoleSegments(segment.division.lines));
  }
  return result;
}
