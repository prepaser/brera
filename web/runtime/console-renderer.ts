import { inputText } from "./console-html.js";
import { consoleChoiceIdentity } from "./console-choice-identity.js";
import { consoleLinesState, type ConsoleLinesState } from "./console-model-core.js";
import { consoleFontFamily } from "./console-font-family.js";
import { updateConsoleSelection } from "./console-selection.js";
import { consoleImageFramePlacement } from "./console-image-geometry.js";
import { projectConsoleLines, type ConsoleWrapOptions } from "./console-layout.js";
import { abortableHostWait } from "./runtime-helpers.js";
import { updateConsoleDepths } from "./console-depth.js";
import { consoleChoiceAtPoint } from "./console-hit-test.js";
import type { ConsoleDivision, ConsoleImage, ConsoleLength, ConsoleLine, ConsoleRectangle, ConsoleSegment, ConsoleTooltip, ResolvedConsoleImage, ResolvedConsoleImageFrame } from "./console-types.js";
import type { InputKind } from "./protocol-events.generated.js";

const MAX_UNAVAILABLE_IMAGE_ENTRIES = 65_536;
const MAX_UNAVAILABLE_IMAGE_BYTES = 8 * 1024 * 1024;
const APPEND_MEASURE_BATCH = 64;
const choiceIdentities = new WeakMap<HTMLButtonElement, object>();
const choiceLabels = new WeakMap<object, string>();

interface ConsoleRenderContext {
  readonly activeGeneration: string | null;
  readonly choicesClickable: boolean;
  readonly choiceInputKind: InputKind | null;
  readonly animationInterval: number;
  readonly resolveImage: ((name: string) => Promise<ResolvedConsoleImage | null>) | undefined;
  readonly resolveTooltipImage: ((name: string) => Promise<ResolvedConsoleImage | null>) | undefined;
  readonly imageMaps: WeakMap<HTMLElement, () => Promise<ConsoleImageMap | null>>;
  readonly fontSize: number;
  readonly lineHeight: number;
  readonly pinImagesToBottom: boolean;
  readonly wrapOptions: ConsoleWrapOptions;
  readonly unavailableImages: ReadonlySet<string>;
  readonly unavailableImageSpecs: Readonly<WeakSet<ConsoleImage>>;
  readonly markImageUnavailable: (name: string, image?: ConsoleImage) => boolean;
  readonly clearImageUnavailable: (name: string, image?: ConsoleImage) => void;
  readonly onLayoutChanged: (source: string) => void;
}

function isPlainTextLine(line: ConsoleLine): boolean {
  return line.segments.every((segment) => segment.input === undefined && segment.image === undefined &&
    segment.space === undefined && segment.rectangle === undefined && segment.division === undefined);
}

export class ConsoleRenderer {
  readonly #element: HTMLElement;
  #limit: number;
  readonly #onInput:
    | ((value: string | null, event: MouseEvent, mapColor: Promise<number>, cancelRead: () => void) => boolean)
    | undefined;
  readonly #imageMaps = new WeakMap<HTMLElement, () => Promise<ConsoleImageMap | null>>();
  readonly #unavailableImages = new Set<string>();
  #unavailableImageBytes = 0;
  #unavailableImageSpecs: WeakSet<ConsoleImage> = new WeakSet();
  #resolveImage: ((name: string) => Promise<ResolvedConsoleImage | null>) | undefined;
  #resolveTooltipImage:
    | ((name: string) => Promise<ResolvedConsoleImage | null>)
    | undefined;
  #animationInterval = 0;
  readonly #rows = new Map<
    number,
    { fingerprint: string | null; element: HTMLElement; line: ConsoleLine }
  >();
  readonly #layoutRows = new Map<number, { line: ConsoleLine; version: string; rows: ConsoleLine[] }>();
  readonly #rowOwners = new Map<number, number>();
  readonly #ownerCounts = new Map<number, number>();
  #activeGeneration: string | null = null;
  #visibleIds: number[] = [];
  readonly #choiceRows = new Map<number, HTMLButtonElement[]>();
  #orderInvalid = true;
  #pinnedBeforeImageRefresh: boolean | undefined;
  #imageRefreshFrame: number | null = null;
  #imageRefreshMeasureVersion = -1;
  readonly #imageRefreshSources = new Set<string>();
  #lastLines: readonly ConsoleLine[] | null = null;
  #lastChoicesClickable = false;
  #lastChoiceInputKind: InputKind | null = null;
  #fontSize = 0;
  #measureVersion = -1;
  #wrapOptions: ConsoleWrapOptions = {
    columns: Number.MAX_SAFE_INTEGER,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
  };

  constructor(
    element: HTMLElement,
    options: {
      limit?: number;
      onInput?: (
        value: string | null,
        event: MouseEvent,
        mapColor: Promise<number>,
        cancelRead: () => void,
      ) => boolean;
    } = {},
  ) {
    this.#element = element;
    updateConsoleSelection(element);
    this.#limit = options.limit ?? 2_000;
    this.#onInput = options.onInput;
    const submit = (event: MouseEvent): void => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      const hit = consoleChoiceAtPoint(this.#element.ownerDocument, event.clientX, event.clientY, target);
      const choice = hit && this.#element.contains(hit) ? hit : null;
      const value =
        choice && !choice.disabled && choice.dataset.input !== undefined
          ? choice.dataset.input
          : null;
      const controller = new AbortController();
      const mapColor = choice ? this.#mappedColor(choice, event, controller.signal) : Promise.resolve(0);
      void mapColor.catch(() => undefined);
      if (this.#onInput?.(value, event, mapColor, () => controller.abort())) event.preventDefault();
      else {
        controller.abort();
      }
    };
    this.#element.addEventListener("click", submit);
    this.#element.addEventListener("auxclick", submit);
    this.#element.addEventListener("contextmenu", submit);
    this.#element.addEventListener(
      "scroll",
      () => {
        if (this.#imageRefreshFrame !== null) this.#pinnedBeforeImageRefresh = isAtBottom(this.#element);
        rememberScrollGeometry(this.#element);
      },
      { passive: true },
    );
  }

  setImageResolver(
    resolve: ((name: string) => Promise<ResolvedConsoleImage | null>) | undefined,
  ): void {
    this.invalidateRender({ rememberScrollPin: true, releaseResources: true });
    this.#unavailableImages.clear();
    this.#unavailableImageBytes = 0;
    this.#unavailableImageSpecs = new WeakSet();
    this.#resolveImage = resolve;
  }

  invalidateImages(): void {
    if (!this.#lastLines) return;
    this.#unavailableImages.clear();
    this.#unavailableImageBytes = 0;
    this.#unavailableImageSpecs = new WeakSet();
    let changed = false;
    for (const row of this.#rows.values()) {
      if (!lineUsesImages(row.line)) continue;
      row.fingerprint = null;
      changed = true;
    }
    if (changed || this.#orderInvalid) {
      this.#rememberScrollPin();
      this.render(this.#lastLines, this.#activeGeneration, this.#lastChoicesClickable, this.#lastChoiceInputKind);
    }
  }

  #markImageUnavailable(name: string, image?: ConsoleImage): boolean {
    const alreadyUnavailable = this.#unavailableImages.has(name) ||
      (image !== undefined && this.#unavailableImageSpecs.has(image));
    if (image) this.#unavailableImageSpecs.add(image);
    if (alreadyUnavailable) return false;
    this.#unavailableImages.add(name);
    this.#unavailableImageBytes += imageNameCost(name);
    while (
      this.#unavailableImages.size > MAX_UNAVAILABLE_IMAGE_ENTRIES ||
      this.#unavailableImageBytes > MAX_UNAVAILABLE_IMAGE_BYTES
    ) {
      const oldest = this.#unavailableImages.values().next().value;
      if (oldest === undefined) break;
      this.#unavailableImages.delete(oldest);
      this.#unavailableImageBytes -= imageNameCost(oldest);
    }
    return true;
  }

  #clearImageUnavailable(name: string, image?: ConsoleImage): void {
    if (this.#unavailableImages.delete(name)) {
      this.#unavailableImageBytes -= imageNameCost(name);
    }
    if (image) this.#unavailableImageSpecs.delete(image);
  }

  #rerenderImages(source: string): void {
    if (!this.#lastLines) return;
    this.#imageRefreshSources.add(source);
    this.#imageRefreshMeasureVersion = this.#wrapOptions.measure?.version ?? -1;
    if (this.#imageRefreshMeasureVersion === this.#measureVersion + 1) {
      this.#measureVersion = this.#imageRefreshMeasureVersion;
    }
    if (this.#imageRefreshFrame !== null) return;
    this.#rememberScrollPin();
    this.#imageRefreshFrame = this.#element.ownerDocument.defaultView!.requestAnimationFrame(() => {
      this.#imageRefreshFrame = null;
      if ((this.#wrapOptions.measure?.version ?? -1) === this.#imageRefreshMeasureVersion) {
        this.#measureVersion = this.#imageRefreshMeasureVersion;
      }
      for (const row of this.#rows.values()) {
        if (lineHasNestedImages(row.line, this.#imageRefreshSources)) row.fingerprint = null;
      }
      this.#imageRefreshSources.clear();
      if (this.#lastLines) {
        this.render(this.#lastLines, this.#activeGeneration, this.#lastChoicesClickable, this.#lastChoiceInputKind);
      }
    });
  }

  async #mappedColor(element: HTMLElement, event: MouseEvent, signal: AbortSignal): Promise<number> {
    let image = event.target instanceof Element ? event.target.closest<HTMLElement>(".console-image") : null;
    if (!image || !element.contains(image) || !this.#imageMaps.has(image)) {
      image = (this.#element.ownerDocument.elementsFromPoint?.(event.clientX, event.clientY) ?? [])
        .map((target) => target.closest<HTMLElement>(".console-image"))
        .find((candidate) => candidate !== null && element.contains(candidate) && this.#imageMaps.has(candidate)) ?? null;
    }
    if (image && element.contains(image) && this.#imageMaps.has(image)) element = image;
    const resolveMap = this.#imageMaps.get(element);
    if (!resolveMap) return 0;
    const rect = image?.querySelector("img")?.getBoundingClientRect() ?? element.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return 0;
    const geometry = imageMapGeometry.get(element);
    const localX = (event.clientX - rect.left) / rect.width;
    const localY = (event.clientY - rect.top) / rect.height;
    const map = await abortableHostWait(resolveMap(), signal);
    if (!map) return 0;
    const x = geometry
      ? mapCoordinate(
        geometry.placement.x + localX * geometry.placement.width,
        geometry.width,
        map.width,
      )
      : Math.trunc(localX * map.width);
    const y = geometry
      ? mapCoordinate(
        geometry.placement.y + localY * geometry.placement.height,
        geometry.height,
        map.height,
      )
      : Math.trunc(localY * map.height);
    if (x < 0 || y < 0 || x >= map.width || y >= map.height) return 0;
    return abortableHostWait(Promise.resolve(map.sample(x, y, signal)), signal);
  }

  setTooltipImageResolver(
    resolve: ((name: string) => Promise<ResolvedConsoleImage | null>) | undefined,
  ): void {
    this.invalidateRender({ releaseResources: true });
    this.#resolveTooltipImage = resolve;
  }

  setAnimationInterval(milliseconds: number | null): void {
    const interval = milliseconds === null ? 0 : Math.max(0, milliseconds);
    if (this.#animationInterval === interval) return;
    this.#animationInterval = interval;
    this.invalidateRender({ releaseResources: true });
  }

  setLimit(limit: number): void {
    if (!Number.isSafeInteger(limit) || limit < 0) return;
    const next = limit === 0 ? Number.MAX_SAFE_INTEGER : limit;
    if (next === this.#limit) return;
    this.invalidateRender({ rememberScrollPin: true });
    this.#limit = next;
  }

  private invalidateRender(options: {
    readonly rememberScrollPin?: boolean;
    readonly releaseResources?: boolean;
    readonly rerender?: boolean;
  } = {}): void {
    if (this.#imageRefreshFrame !== null) {
      this.#element.ownerDocument.defaultView!.cancelAnimationFrame(this.#imageRefreshFrame);
      this.#imageRefreshFrame = null;
      this.#imageRefreshSources.clear();
      this.#pinnedBeforeImageRefresh = undefined;
    }
    if (options.rememberScrollPin) this.#rememberScrollPin();
    if (options.releaseResources) cleanupRenderResources(this.#element, this.#imageMaps);
    this.#rows.clear();
    this.#layoutRows.clear();
    this.#orderInvalid = true;
    if (options.rerender && this.#lastLines) {
      this.render(this.#lastLines, this.#activeGeneration, this.#lastChoicesClickable, this.#lastChoiceInputKind);
    }
  }

  setWrapOptions(options: ConsoleWrapOptions): void {
    if (
      !Number.isSafeInteger(options.columns) || options.columns <= 0 ||
      (options.maxRows !== undefined &&
        (!Number.isSafeInteger(options.maxRows) || options.maxRows <= 0))
    ) return;
    if (
      this.#wrapOptions.columns === options.columns &&
      this.#wrapOptions.buttonWrap === options.buttonWrap &&
      this.#wrapOptions.compatiLinefeedAs1739 === options.compatiLinefeedAs1739 &&
      this.#wrapOptions.maxRows === options.maxRows &&
      this.#wrapOptions.columnWidth === options.columnWidth &&
      this.#wrapOptions.measure === options.measure &&
      this.#measureVersion === (options.measure?.version ?? -1)
    ) return;
    this.#wrapOptions = { ...options };
    this.invalidateRender({ rememberScrollPin: true });
  }

  render(
    lines: readonly ConsoleLine[],
    activeGeneration: string | null = null,
    choicesClickable = false,
    choiceInputKind: InputKind | null = null,
  ): void {
    const previousLines = this.#lastLines;
    const focused = this.#element.ownerDocument.activeElement;
    const focusIdentity = focused instanceof HTMLButtonElement && this.#element.contains(focused) &&
      !focused.disabled && activeGeneration !== null && activeGeneration === this.#activeGeneration && choicesClickable
      ? choiceIdentities.get(focused)
      : undefined;
    this.#lastLines = lines;
    const clickabilityChanged =
      this.#lastChoicesClickable !== choicesClickable ||
      this.#lastChoiceInputKind !== choiceInputKind;
    this.#lastChoicesClickable = choicesClickable;
    this.#lastChoiceInputKind = choiceInputKind;
    const fontSize = Number.parseFloat(getComputedStyle(this.#element).fontSize) || 16;
    const measureVersion = this.#wrapOptions.measure?.version ?? -1;
    if (measureVersion !== this.#measureVersion) {
      this.#rows.clear();
      this.#layoutRows.clear();
      this.#orderInvalid = true;
      this.#measureVersion = measureVersion;
    }
    const computedLineHeight = Number.parseFloat(getComputedStyle(this.#element).lineHeight);
    const lineHeight = Number.isFinite(computedLineHeight) && computedLineHeight > 0
      ? computedLineHeight
      : fontSize * 1.25;
    if (fontSize !== this.#fontSize) {
      cleanupRenderResources(this.#element, this.#imageMaps);
      this.#rows.clear();
      this.#layoutRows.clear();
      this.#orderInvalid = true;
      this.#fontSize = fontSize;
    }
    const { maxRows: _maxRows, ...baseRenderOptions } = this.#wrapOptions;
    if (this.#wrapOptions.measure) {
      baseRenderOptions.columnWidth = this.#wrapOptions.measure.columnWidth;
    }
    const rowLimit = this.#limit === Number.MAX_SAFE_INTEGER
      ? 20_000
      : this.#limit;
    const renderOptions = {
      ...baseRenderOptions,
      maxRows: rowLimit,
      positionScale: fontSize / 100,
    };
    const layoutVersion = JSON.stringify([
      renderOptions.columns,
      renderOptions.buttonWrap,
      renderOptions.compatiLinefeedAs1739,
      renderOptions.columnWidth,
      renderOptions.positionScale,
      renderOptions.measure?.version ?? -1,
      rowLimit,
    ]);
    const choiceLayoutVersion = JSON.stringify([
      layoutVersion,
      activeGeneration,
      choicesClickable,
      choiceInputKind,
    ]);
    const context: ConsoleRenderContext = {
      activeGeneration,
      choicesClickable,
      choiceInputKind,
      animationInterval: this.#animationInterval,
      resolveImage: this.#resolveImage,
      resolveTooltipImage: this.#resolveTooltipImage,
      imageMaps: this.#imageMaps,
      fontSize,
      lineHeight,
      pinImagesToBottom: true,
      wrapOptions: renderOptions,
      unavailableImages: this.#unavailableImages,
      unavailableImageSpecs: this.#unavailableImageSpecs,
      markImageUnavailable: (name, image) => this.#markImageUnavailable(name, image),
      clearImageUnavailable: (name, image) => this.#clearImageUnavailable(name, image),
      onLayoutChanged: (source) => this.#rerenderImages(source),
    };
    const previousState = (previousLines as (readonly ConsoleLine[] & { [consoleLinesState]?: ConsoleLinesState }) | null)?.[consoleLinesState];
    const state = (lines as readonly ConsoleLine[] & { [consoleLinesState]?: ConsoleLinesState })[consoleLinesState];
    const previousEnd = previousState ? previousState.first + previousState.committed : 0;
    const plain = this.#choiceRows.size === 0;
    if (previousState && state && previousState.owner === state.owner && previousState.epoch === state.epoch &&
      !previousState.open && !state.open && state.first === previousState.first && state.committed === previousState.committed &&
      !this.#orderInvalid && this.#imageRefreshFrame === null && this.#pinnedBeforeImageRefresh === undefined &&
      this.#onlyHistoricalChoices(activeGeneration)) {
      this.#activeGeneration = activeGeneration;
      if (isAtBottom(this.#element)) setScrollTop(this.#element, this.#element.scrollHeight);
      rememberScrollGeometry(this.#element);
      return;
    }
    if (previousState && state && previousState.owner === state.owner && previousState.epoch === state.epoch &&
      !previousState.open && !state.open && state.first >= previousState.first && state.first < previousEnd &&
      state.first + state.committed > previousEnd &&
      !this.#orderInvalid && (plain || (!clickabilityChanged && activeGeneration === this.#activeGeneration)) &&
      this.#imageRefreshFrame === null && this.#pinnedBeforeImageRefresh === undefined) {
      const removed = previousLines!.slice(0, state.first - previousState.first);
      this.#activeGeneration = activeGeneration;
      this.appendLines(removed, lines.slice(previousEnd - state.first), rowLimit, layoutVersion, choiceLayoutVersion, context);
      return;
    }
    const projectedChunks: ConsoleLine[][] = [];
    const projectedOwners: number[] = [];
    let projectedCount = 0;
    const layoutIds = new Set<number>();
    for (let index = lines.length - 1; index >= 0; index -= 1) {
      const line = lines[index]!;
      layoutIds.add(line.id);
      let cached = this.#layoutRows.get(line.id);
      const version = lineLayoutVersion(line, activeGeneration, layoutVersion, choiceLayoutVersion);
      if (!cached || cached.line !== line || cached.version !== version) {
        cached = {
          line,
          version,
          rows: projectConsoleLines([line], renderOptions),
        };
        this.#layoutRows.set(line.id, cached);
      }
      projectedChunks.push(cached.rows);
      projectedOwners.push(line.id);
      projectedCount += cached.rows.length;
      if (projectedCount >= rowLimit) break;
    }
    for (const id of this.#layoutRows.keys()) {
      if (!layoutIds.has(id)) this.#layoutRows.delete(id);
    }
    const visibleWithOwners = projectedChunks.reverse().flatMap((rows, index) =>
      rows.map((line) => ({ line, owner: projectedOwners[projectedOwners.length - 1 - index]! })),
    ).slice(-rowLimit);
    const visible = visibleWithOwners.map(({ line }) => line);
    this.#rowOwners.clear();
    this.#ownerCounts.clear();
    for (const { line, owner } of visibleWithOwners) {
      this.#rowOwners.set(line.id, owner);
      this.#ownerCounts.set(owner, (this.#ownerCounts.get(owner) ?? 0) + 1);
    }
    const atBottom = this.#pinnedBeforeImageRefresh ?? isAtBottom(this.#element);
    this.#pinnedBeforeImageRefresh = undefined;
    const retained = new Set<number>();
    const elements: HTMLElement[] = [];
    const visibleIds = visible.map((line) => line.id);
    const shift = this.#visibleIds.length === 0 ? 0 : this.#visibleIds.indexOf(visibleIds[0] ?? -1);
    const scrollAnchor = !atBottom && shift !== 0 ? captureScrollAnchor(this.#element) : null;
    const appendCompatible =
      !this.#orderInvalid &&
      shift >= 0 &&
      this.#visibleIds
        .slice(shift)
        .every((id, index) => id === visibleIds[index]);
    if (appendCompatible) {
      for (let index = 0; index < shift; index += 1) {
        const element = this.#element.firstElementChild;
        if (element) cleanupRenderResources(element, this.#imageMaps);
        element?.remove();
      }
    }

    const previousGeneration = this.#activeGeneration;
    const generationChanged = previousGeneration !== activeGeneration;
    let choicesChanged = false;
    for (const line of visible) {
      retained.add(line.id);
      let cached = this.#rows.get(line.id);
      const choiceChanged =
        generationChanged &&
        (lineHasGeneration(line, previousGeneration) ||
          lineHasGeneration(line, activeGeneration));
      const previousElement = cached?.element;
      if (!cached || cached.fingerprint === null || cached.line !== line || choiceChanged ||
          (clickabilityChanged && lineHasInteractiveContent(line) &&
            historicalChoice(line, previousGeneration, activeGeneration) === undefined)) {
        const fingerprint = lineFingerprint(
          line,
          activeGeneration,
          choicesClickable,
          choiceInputKind,
          this.#animationInterval,
        );
        if (cached?.fingerprint === fingerprint) {
          cached.line = line;
        } else {
          cached = {
            fingerprint,
            element: renderLine(line, context),
            line,
          };
          this.#rows.set(line.id, cached);
          choicesChanged = this.#trackChoiceRow(line.id, cached.element) || choicesChanged;
        }
      }
      if (appendCompatible && cached.element !== previousElement) {
        if (previousElement?.isConnected) {
          cleanupRenderResources(previousElement, this.#imageMaps);
          previousElement.replaceWith(cached.element);
        } else {
          this.#element.append(cached.element);
        }
      }
      elements.push(cached.element);
    }
    for (const [id, cached] of this.#rows) {
      if (!retained.has(id)) {
        cleanupRenderResources(cached.element, this.#imageMaps);
        this.#rows.delete(id);
        choicesChanged = this.#choiceRows.delete(id) || choicesChanged;
      }
    }
    for (const id of this.#choiceRows.keys()) {
      if (!retained.has(id)) {
        this.#choiceRows.delete(id);
        choicesChanged = true;
      }
    }
    const mounted = new Set<Element>(elements);
    for (const child of this.#element.children) {
      if (!mounted.has(child)) cleanupRenderResources(child, this.#imageMaps);
    }
    if (!appendCompatible) {
      for (let index = 0; index < elements.length; index += 1) {
        const expected = elements[index];
        const current = this.#element.children[index];
        if (expected && current !== expected) this.#element.insertBefore(expected, current ?? null);
      }
      while (this.#element.children.length > elements.length) {
        const child = this.#element.lastElementChild;
        if (child) cleanupRenderResources(child, this.#imageMaps);
        child?.remove();
      }
    }
    this.#activeGeneration = activeGeneration;
    choicesChanged ||= this.#choiceRows.size > 0 && (this.#visibleIds.length !== visibleIds.length ||
      this.#visibleIds.some((id, index) => id !== visibleIds[index]));
    this.#visibleIds = visibleIds;
    if (choicesChanged) this.#updateChoiceTabs();
    this.#orderInvalid = false;
    if (atBottom) setScrollTop(this.#element, this.#element.scrollHeight);
    else restoreScrollAnchor(this.#element, scrollAnchor);
    rememberScrollGeometry(this.#element);
    updateConsoleSelection(this.#element);
    updateConsoleDepths(this.#element);
    const active = this.#element.ownerDocument.activeElement;
    if (focusIdentity && (active === this.#element.ownerDocument.body || !active?.isConnected)) {
      const replacement = [...this.#element.querySelectorAll<HTMLButtonElement>("button.console-choice")]
        .find((button) => !button.disabled && choiceIdentities.get(button) === focusIdentity);
      replacement?.focus({ preventScroll: true });
    }
  }

  private appendLines(
    removed: readonly ConsoleLine[],
    lines: readonly ConsoleLine[],
    rowLimit: number,
    layoutVersion: string,
    choiceLayoutVersion: string,
    context: ConsoleRenderContext,
  ): void {
    const atBottom = this.#pinnedBeforeImageRefresh ?? isAtBottom(this.#element);
    this.#pinnedBeforeImageRefresh = undefined;
    const scrollAnchor = !atBottom && (removed.length > 0 || this.#visibleIds.length + lines.length > rowLimit)
      ? captureScrollAnchor(this.#element) : null;
    let depthChanged = false;
    let choicesChanged = false;
    if (removed.length) {
      const removedIds = new Set(removed.map((line) => line.id));
      while (this.#visibleIds.length && removedIds.has(this.#rowOwners.get(this.#visibleIds[0]!)!)) {
        choicesChanged = this.#choiceRows.has(this.#visibleIds[0]!) || choicesChanged;
        depthChanged = this.removeFirstRow() || depthChanged;
      }
    }
    for (let index = 0; index < lines.length;) {
      const start = index;
      let projected: ConsoleLine[][] | undefined;
      if (isPlainTextLine(lines[index]!)) {
        projected = [];
        let rowCount = 0;
        do {
          const rows = projectConsoleLines([lines[index]!], context.wrapOptions);
          projected.push(rows);
          rowCount += rows.length;
          index += 1;
        } while (index < lines.length && index - start < APPEND_MEASURE_BATCH && rowCount < rowLimit && isPlainTextLine(lines[index]!));
      } else {
        index += 1;
      }
      for (let offset = start; offset < index; offset += 1) {
        const line = lines[offset]!;
        const rows = projected?.[offset - start] ?? projectConsoleLines([line], context.wrapOptions);
        const version = lineLayoutVersion(line, context.activeGeneration, layoutVersion, choiceLayoutVersion);
        this.#layoutRows.set(line.id, { line, version, rows });
        for (const row of rows) {
          const element = renderLine(row, context);
          this.#rows.set(row.id, {
            fingerprint: lineFingerprint(row, context.activeGeneration, context.choicesClickable, context.choiceInputKind, context.animationInterval),
            element,
            line: row,
          });
          choicesChanged = this.#trackChoiceRow(row.id, element) || choicesChanged;
          this.#rowOwners.set(row.id, line.id);
          this.#ownerCounts.set(line.id, (this.#ownerCounts.get(line.id) ?? 0) + 1);
          this.#visibleIds.push(row.id);
          this.#element.append(element);
          depthChanged ||= row.segments.some((segment) => segment.division !== undefined);
          while (this.#visibleIds.length > rowLimit) {
            choicesChanged = this.#choiceRows.has(this.#visibleIds[0]!) || choicesChanged;
            depthChanged = this.removeFirstRow() || depthChanged;
          }
        }
      }
    }
    if (choicesChanged) this.#updateChoiceTabs();
    if (atBottom) setScrollTop(this.#element, this.#element.scrollHeight);
    else restoreScrollAnchor(this.#element, scrollAnchor);
    rememberScrollGeometry(this.#element);
    updateConsoleSelection(this.#element);
    if (depthChanged) updateConsoleDepths(this.#element);
  }

  private removeFirstRow(): boolean {
    const id = this.#visibleIds.shift()!;
    this.#choiceRows.delete(id);
    const owner = this.#rowOwners.get(id)!;
    const cached = this.#rows.get(id);
    if (cached) {
      cleanupRenderResources(cached.element, this.#imageMaps);
      cached.element.remove();
      this.#rows.delete(id);
    }
    this.#rowOwners.delete(id);
    const remaining = this.#ownerCounts.get(owner)! - 1;
    if (remaining) this.#ownerCounts.set(owner, remaining);
    else {
      this.#ownerCounts.delete(owner);
      this.#layoutRows.delete(owner);
    }
    return cached?.line.segments.some((segment) => segment.division !== undefined) ?? false;
  }

  #onlyHistoricalChoices(next: string | null): boolean {
    for (const buttons of this.#choiceRows.values()) {
      for (const button of buttons) {
        const generation = button.dataset.inputGeneration;
        if (generation === undefined || generation === this.#activeGeneration || generation === next) return false;
      }
    }
    return true;
  }

  #trackChoiceRow(id: number, element: HTMLElement): boolean {
    const previous = this.#choiceRows.delete(id);
    const buttons = [...element.querySelectorAll<HTMLButtonElement>("button.console-choice")];
    if (buttons.length) this.#choiceRows.set(id, buttons);
    return previous || buttons.length > 0;
  }

  #updateChoiceTabs(): void {
    const seen = new Set<object>();
    const grouped = new Map<string, object>();
    const labels = new Map<object, string>();
    for (const id of this.#visibleIds) {
      for (const button of this.#choiceRows.get(id) ?? []) {
        if (button.disabled) continue;
        let identity = choiceIdentities.get(button);
        if (!identity) continue;
        if (button.dataset.buttonGroup) {
          const key = `${button.dataset.inputGeneration ?? ""}:${button.dataset.buttonGroup}`;
          identity = grouped.get(key) ?? identity;
          grouped.set(key, identity);
          choiceIdentities.set(button, identity);
        }
        labels.set(identity, (labels.get(identity) ?? "") + (button.textContent ?? ""));
      }
    }
    for (const [identity, label] of labels) {
      if (label.length > (choiceLabels.get(identity)?.length ?? 0)) choiceLabels.set(identity, label);
    }
    for (const id of this.#visibleIds) {
      for (const button of this.#choiceRows.get(id) ?? []) {
        const identity = choiceIdentities.get(button);
        if (!identity || button.disabled) continue;
        button.tabIndex = seen.has(identity) ? -1 : 0;
        const label = choiceLabels.get(identity);
        if (label) button.setAttribute("aria-label", label);
        seen.add(identity);
      }
    }
  }

  #rememberScrollPin(): void {
    if (this.#pinnedBeforeImageRefresh !== undefined) return;
    this.#pinnedBeforeImageRefresh = isAtBottom(this.#element);
  }
}

function mapCoordinate(position: number, rawSize: number, mapSize: number): number {
  const size = Math.abs(rawSize);
  const pixel = Math.floor((position * mapSize) / size);
  return rawSize < 0 ? mapSize - 1 - pixel : pixel;
}

function lineHasInteractiveContent(line: ConsoleLine): boolean {
  return line.segments.some((segment) =>
    segment.input !== undefined || segment.buttonGroup !== undefined || segment.division !== undefined);
}

function historicalChoice(line: ConsoleLine, previous: string | null, current: string | null): string | undefined {
  if (line.segments.length !== 1) return;
  const segment = line.segments[0]!;
  const generation = segment.inputGeneration;
  if (segment.input === undefined || segment.division || generation === undefined || generation === previous || generation === current) return;
  return generation;
}

function lineLayoutVersion(line: ConsoleLine, generation: string | null, layout: string, choiceLayout: string): string {
  const historical = historicalChoice(line, null, generation);
  return historical !== undefined ? `${layout}\0${historical}` : lineHasInteractiveContent(line) ? choiceLayout : layout;
}

function lineUsesImages(line: ConsoleLine): boolean {
  return line.segments.some((segment) =>
    segment.image || segment.tooltip?.image || segment.division?.lines.some(lineUsesImages));
}

function lineHasNestedImages(line: ConsoleLine, sources: ReadonlySet<string>): boolean {
  return line.segments.some((segment) => segment.division?.lines.some((nested) =>
    nested.segments.some((child) => child.image !== undefined && sources.has(child.image.source)) ||
      lineHasNestedImages(nested, sources)));
}

function lineHasGeneration(line: ConsoleLine, generation: string | null): boolean {
  if (generation === null) return false;
  return line.segments.some(
    (segment) =>
      segment.inputGeneration === generation ||
      segment.division?.lines.some((nested) => lineHasGeneration(nested, generation)),
  );
}

function renderLine(
  line: ConsoleLine,
  context: ConsoleRenderContext,
): HTMLElement {
  const {
    activeGeneration, choicesClickable, choiceInputKind, animationInterval,
    resolveImage, resolveTooltipImage, imageMaps, fontSize, lineHeight,
    pinImagesToBottom, wrapOptions, unavailableImages, unavailableImageSpecs,
    markImageUnavailable, clearImageUnavailable, onLayoutChanged,
  } = context;
  const row = document.createElement("div");
  row.className = "line console-line";
  if (line.single) row.classList.add("single-line");
  if (line.transient) row.dataset.transient = "true";
  if (line.noBreak) row.classList.add("no-break");
  row.dataset.lineId = String(line.id);
  row.style.textAlign = line.alignment.toLowerCase();
  if (line.segments.length === 0) {
    row.textContent = "\u00a0";
    return row;
  }
  let group: { id: number; element: HTMLButtonElement } | undefined;
  for (const segment of line.segments) {
    if (segment.buttonGroup === undefined || segment.input === undefined) {
      group = undefined;
    } else if (group?.id !== segment.buttonGroup) {
      const element = document.createElement("button");
      configureChoice(element, segment, activeGeneration, choicesClickable, choiceInputKind);
      mountPosition(element, segment.position, fontSize);
      if (segment.tooltip) mountTooltip(element, segment.tooltip, resolveTooltipImage);
      group = { id: segment.buttonGroup, element };
      row.append(element);
    }
    const parent = group?.element ?? row;
    if (segment.space !== undefined) {
      const space = document.createElement("span");
      space.className = "console-space";
      const width = segment.space.pixels
        ? `${segment.space.value}px`
        : `${segment.space.value / 100}em`;
      space.style.width = segment.space.value < 0 ? "0px" : width;
      if (segment.space.value < 0) space.style.marginInlineEnd = width;
      if (!group) mountPosition(space, segment.position, fontSize);
      parent.append(space);
      continue;
    }
    const element =
      segment.input === undefined || group
        ? document.createElement("span")
        : document.createElement("button");
    element.textContent = segment.text;
    if (segment.columnInset) {
      const side = segment.columnInset < 0 ? "paddingInlineStart" : "paddingInlineEnd";
      element.style[side] = `${Math.abs(segment.columnInset)}px`;
    }
    if (segment.color !== undefined) {
      element.style.color = `#${segment.color.toString(16).padStart(6, "0")}`;
      element.style.setProperty("--console-selection-color", element.style.color);
    }
    if (segment.buttonColor !== undefined) {
      element.classList.add("console-button-colored");
      element.style.setProperty(
        "--console-button-color",
        `#${segment.buttonColor.toString(16).padStart(6, "0")}`,
      );
    }
    if (segment.background !== undefined) {
      element.style.backgroundColor = `#${segment.background.toString(16).padStart(6, "0")}`;
    }
    if (segment.font !== undefined) {
      element.style.fontFamily = consoleFontFamily(segment.font);
    }
    if (segment.style !== undefined) {
      element.style.fontWeight = segment.style & 1 ? "700" : "";
      element.style.fontStyle = segment.style & 2 ? "italic" : "";
      const decorations = [
        ...(segment.style & 4 ? ["line-through"] : []),
        ...(segment.style & 8 ? ["underline"] : []),
      ];
      element.style.textDecoration = decorations.join(" ");
    }
    if (!group) mountPosition(element, segment.position, fontSize);
    if (element instanceof HTMLButtonElement && segment.input !== undefined) {
      configureChoice(element, segment, activeGeneration, choicesClickable, choiceInputKind);
    }
    const hoverTarget = group?.element ?? element;
    if (segment.image) {
      const imageSpec = segment.image;
      element.classList.add("console-image");
      const imageMount = nextImageMount(element);
      const clearImageMap = (): void => {
        if (imageMounts.get(element) === imageMount) imageMaps?.delete(element);
      };
      if (resolveImage) {
        const fallback = (allowDisconnected = false): void => {
          if (!allowDisconnected && !imageMountCurrent(element, imageMount)) return;
          clearImageMap();
          const firstFailure = markImageUnavailable(imageSpec.source, imageSpec);
          const measuredFailure = wrapOptions.measure?.markImageUnavailable(
            imageSpec.source,
            imageSpec,
          ) ?? false;
          element.style.width = "";
          element.style.height = `${lineHeight}px`;
          element.style.lineHeight = `${lineHeight}px`;
          element.classList.add("console-image-fallback");
          element.textContent = segment.text;
          if (firstFailure || measuredFailure) onLayoutChanged(imageSpec.source);
        };
        if (
          unavailableImages.has(imageSpec.source) ||
          unavailableImageSpecs.has(imageSpec)
        ) {
          fallback(true);
        } else {
          element.textContent = "";
          const width = wrapOptions.measure?.measureSegment(segment)
            ?? unit(imageSpec.width, imageSpec.widthPx, fontSize);
          element.style.width = `${Math.abs(width)}px`;
          element.style.height = `${lineHeight}px`;
          void resolveImage(imageSpec.source)
            .then((image) => {
              if (!imageMountCurrent(element, imageMount)) return;
              if (!image) {
                fallback();
                return;
              }
              clearImageUnavailable(imageSpec.source, imageSpec);
              element.classList.remove("console-image-fallback");
              element.style.lineHeight = "";
              if (wrapOptions.measure?.setImageSize(
                imageSpec.source,
                image.width,
                image.height,
                imageSpec,
              )) {
                onLayoutChanged(imageSpec.source);
              }
              const layout = mountImagePinned(
                element,
                imageSpec,
                image,
                animationInterval,
                fontSize,
                lineHeight,
                imageMount,
                undefined,
                pinImagesToBottom,
              );
              if (!layout) {
                clearImageMap();
                return;
              }
              if (imageSpec.mappingSource) {
                const mappingSource = imageSpec.mappingSource;
                let cached: ConsoleImageMap | null = null;
                let pending: Promise<ConsoleImageMap | null> | null = null;
                const map = (): Promise<ConsoleImageMap | null> => {
                  if (cached) return Promise.resolve(cached);
                  if (pending) return pending;
                  pending = Promise.resolve().then(() => resolveImage(mappingSource))
                    .then((mapping) => mapping ? imageMap(mapping) : null)
                    .then((value) => { cached = value; return value; })
                    .finally(() => { pending = null; });
                  return pending;
                };
                if (imageMountCurrent(element, imageMount)) {
                  imageMaps?.set(element, map);
                  void map().catch(() => undefined);
                }
              }
              if (!imageSpec.buttonSource) return;
              void resolveImage(imageSpec.buttonSource)
                .then((buttonImage) => {
                  if (!buttonImage || !imageMountCurrent(element, imageMount)) return;
                  hoverTarget.addEventListener("pointerenter", () => {
                    if (hoverTarget instanceof HTMLButtonElement && hoverTarget.disabled) return;
                    mountImagePinned(
                      element,
                      imageSpec,
                      buttonImage,
                      animationInterval,
                      fontSize,
                      lineHeight,
                      undefined,
                      layout,
                      pinImagesToBottom,
                    );
                  });
                  hoverTarget.addEventListener("pointerleave", () => {
                    mountImagePinned(
                      element,
                      imageSpec,
                      image,
                      animationInterval,
                      fontSize,
                      lineHeight,
                      undefined,
                      layout,
                      pinImagesToBottom,
                    );
                  });
                  if (hoverTarget.matches(":hover") && !(hoverTarget instanceof HTMLButtonElement && hoverTarget.disabled)) {
                    mountImagePinned(
                      element,
                      imageSpec,
                      buttonImage,
                      animationInterval,
                      fontSize,
                      lineHeight,
                      undefined,
                      layout,
                      pinImagesToBottom,
                    );
                  }
                })
                .catch(() => undefined);
            })
            .catch(() => fallback());
        }
      }
    }
    if (segment.rectangle) {
      mountRectangle(element, segment.rectangle, fontSize, lineHeight, hoverTarget);
    }
    if (segment.division) {
      mountDivision(
        element,
        segment.division,
        context,
      );
    }
    if (segment.tooltip && !group) {
      mountTooltip(element, segment.tooltip, resolveTooltipImage);
    }
    parent.append(element);
  }
  return row;
}

function configureChoice(
  element: HTMLButtonElement,
  segment: ConsoleSegment,
  activeGeneration: string | null,
  clickable: boolean,
  inputKind: InputKind | null,
): void {
  if (segment.input === undefined) return;
  choiceIdentities.set(element, consoleChoiceIdentity(segment));
  element.type = "button";
  element.className = "choice console-choice";
  element.dataset.input = inputText(segment.input);
  element.dataset.inputType = segment.input.type;
  if (segment.inputGeneration !== undefined) element.dataset.inputGeneration = segment.inputGeneration;
  if (segment.buttonGroup !== undefined) element.dataset.buttonGroup = String(segment.buttonGroup);
  const current = activeGeneration !== null && segment.inputGeneration === activeGeneration;
  if (choicePointable(segment, activeGeneration, inputKind)) element.dataset.pointable = "true";
  if (current && inputKind === "primitiveMouseKey") element.dataset.primitiveActive = "true";
  element.disabled =
    !clickable ||
    activeGeneration === null ||
    segment.inputGeneration !== activeGeneration ||
    (inputKind === "integer" && segment.input.type !== "int");
}

function choicePointable(segment: ConsoleSegment, activeGeneration: string | null, inputKind: InputKind | null): boolean {
  if (!segment.input) return false;
  if (inputKind === null && segment.inputGeneration === undefined) return true;
  return activeGeneration !== null && segment.inputGeneration === activeGeneration &&
    (inputKind !== "integer" || segment.input.type === "int");
}

function imageNameCost(name: string): number {
  return name.length * 2 + 64;
}

let nextTooltipId = 0;

function mountTooltip(
  target: HTMLElement,
  spec: ConsoleTooltip,
  resolveImage?: (name: string) => Promise<ResolvedConsoleImage | null>,
): void {
  target.dataset.tooltip = spec.content;
  target.title = spec.content.replaceAll("<br>", "\n");
  const tooltipId = `brera-tooltip-${++nextTooltipId}`;
  let showTimer = 0;
  let hideTimer = 0;
  let tooltip: HTMLDivElement | null = null;
  let generation = 0;
  let x = 0;
  let y = 0;
  let hovered = false;
  let focused = false;
  let descriptionAttached = false;
  let viewportListening = false;
  const clearTimers = (): void => {
    window.clearTimeout(showTimer);
    window.clearTimeout(hideTimer);
    showTimer = 0;
    hideTimer = 0;
  };
  const viewport = globalThis.visualViewport;
  const reposition = (): void => {
    if (tooltip) place();
  };
  const stopViewportListeners = (): void => {
    if (!viewportListening) return;
    viewportListening = false;
    globalThis.removeEventListener("resize", reposition);
    viewport?.removeEventListener("resize", reposition);
  };
  const startViewportListeners = (): void => {
    if (viewportListening) return;
    viewportListening = true;
    globalThis.addEventListener("resize", reposition);
    viewport?.addEventListener("resize", reposition);
  };
  const detachDescription = (): void => {
    if (!descriptionAttached) return;
    const describedBy = target.getAttribute("aria-describedby")?.split(/\s+/u).filter(Boolean) ?? [];
    const remaining = describedBy.filter((id) => id !== tooltipId);
    if (remaining.length) target.setAttribute("aria-describedby", remaining.join(" "));
    else target.removeAttribute("aria-describedby");
    descriptionAttached = false;
  };
  const hide = (force = false): void => {
    if (!force && (hovered || focused)) return;
    generation += 1;
    clearTimers();
    tooltip?.remove();
    tooltip = null;
    detachDescription();
    stopViewportListeners();
  };
  tooltipCleanups.set(target, () => hide(true));
  const place = (): void => {
    if (!tooltip) return;
    const gap = 12;
    const bounds = tooltip.getBoundingClientRect();
    const viewportWidth = viewport?.width ?? innerWidth;
    const viewportHeight = viewport?.height ?? innerHeight;
    tooltip.style.left = `${Math.max(0, Math.min(x + gap, viewportWidth - bounds.width))}px`;
    tooltip.style.top = `${Math.max(0, Math.min(y + gap, viewportHeight - bounds.height))}px`;
  };
  const showText = (container: HTMLDivElement): void => {
    container.textContent = spec.content.replaceAll("<br>", "\n");
    container.style.color = rgb(spec.foreground);
    container.style.backgroundColor = rgb(spec.background);
    if (!spec.custom) return;
    if (spec.font) container.style.fontFamily = `var(--brera-font-force, ${spec.font}, var(--brera-font-override, "Brera Era Mono", ui-monospace, monospace))`;
    if (Number.isFinite(spec.fontSize) && spec.fontSize > 0) {
      container.style.fontSize = `${spec.fontSize}px`;
    }
    if (spec.format & 1) container.style.textAlign = "center";
    if (spec.format & 2) container.style.textAlign = "right";
    if (spec.format & 0x20) container.style.whiteSpace = "pre";
  };
  const show = (): void => {
    showTimer = 0;
    if (!target.isConnected || (!hovered && !focused) || tooltip) return;
    const current = ++generation;
    const container = document.createElement("div");
    tooltip = container;
    container.className = `brera-tooltip${spec.image ? " brera-tooltip--img" : ""}`;
    container.id = tooltipId;
    container.setAttribute("role", "tooltip");
    document.body.append(container);
    const describedBy = target.getAttribute("aria-describedby")?.split(/\s+/u).filter(Boolean) ?? [];
    if (!describedBy.includes(tooltipId)) {
      target.setAttribute("aria-describedby", [...describedBy, tooltipId].join(" "));
    }
    descriptionAttached = true;
    startViewportListeners();
    if (spec.image && resolveImage) {
      void resolveImage(spec.content)
        .then((image) => {
          if (generation !== current || tooltip !== container || !container.isConnected) return;
          if (!image?.url) {
            container.classList.remove("brera-tooltip--img");
            showText(container);
          } else {

            const element = document.createElement("img");
            element.src = image.url;
            element.alt = "";
            element.width = image.width;
            element.height = image.height;
            container.replaceChildren(element);
          }
          place();
        })
        .catch(() => {
          if (generation !== current || tooltip !== container || !container.isConnected) return;
          container.classList.remove("brera-tooltip--img");
          showText(container);
          place();
        });
    } else {
      showText(container);
    }
    place();
    if (spec.duration > 0) hideTimer = window.setTimeout(() => hide(true), spec.duration);
  };
  const scheduleShow = (): void => {
    if (tooltip || !target.isConnected) return;
    clearTimers();
    showTimer = window.setTimeout(show, spec.delay);
  };
  target.addEventListener("pointerenter", (event) => {
    hovered = true;
    x = event.clientX;
    y = event.clientY;
    scheduleShow();
  });
  target.addEventListener("pointermove", (event) => {
    x = event.clientX;
    y = event.clientY;
    place();
  });
  target.addEventListener("pointerleave", () => {
    hovered = false;
    hide();
  });
  target.addEventListener("focusin", () => {
    focused = true;
    const bounds = target.getBoundingClientRect();
    x = bounds.left;
    y = bounds.bottom;
    scheduleShow();
  });
  target.addEventListener("focusout", (event) => {
    if (event.relatedTarget instanceof Node && target.contains(event.relatedTarget)) return;
    focused = false;
    hide();
  });
}

const tooltipCleanups = new WeakMap<Element, () => void>();

function cleanupTooltips(root: Element): void {
  tooltipCleanups.get(root)?.();
  for (const target of root.querySelectorAll("[data-tooltip]")) {
    tooltipCleanups.get(target)?.();
  }
}

function cleanupRenderResources(
  root: Element,
  imageMaps?: WeakMap<HTMLElement, () => Promise<ConsoleImageMap | null>>,
): void {
  cleanupTooltips(root);
  cleanupDivisions(root);
  cleanupImages(root, imageMaps);
}

function cleanupDivisions(root: Element): void {
  const cleanup = (element: Element): void => {
    if (!(element instanceof HTMLElement)) return;
    absoluteDivisionCleanups.get(element)?.();
    absoluteDivisionCleanups.delete(element);
  };
  if (root.classList.contains("console-division-segment")) cleanup(root);
  for (const element of root.querySelectorAll(".console-division-segment")) cleanup(element);
}

function lineFingerprint(
  line: ConsoleLine,
  activeGeneration: string | null,
  choicesClickable: boolean,
  choiceInputKind: InputKind | null,
  animationInterval: number,
): string {
  return JSON.stringify([
    line.alignment,
    line.noBreak,
    line.single,
    line.transient,
    animationInterval,
    line.segments.map((segment) => [
      segment.text,
      segment.columnInset,
      segment.color,
      segment.background,
      segment.buttonColor,
      segment.font,
      segment.style,
      segment.noBreak,
      segment.position,
      segment.inputGeneration,
      segment.buttonGroup,
      segment.input && [segment.input.type, inputText(segment.input)],
      choicePointable(segment, activeGeneration, choiceInputKind),
      choiceInputKind === "primitiveMouseKey" && activeGeneration !== null && segment.inputGeneration === activeGeneration,
      segment.input !== undefined &&
        choicesClickable &&
        segment.inputGeneration === activeGeneration &&
        (choiceInputKind !== "integer" || segment.input.type === "int"),
      segment.image,
      segment.space,
      segment.rectangle,
      segment.division && [
        segment.division.x,
        segment.division.y,
        segment.division.width,
        segment.division.height,
        segment.division.depth,
        segment.division.color,
        segment.division.relative,
        segment.division.margin,
        segment.division.padding,
        segment.division.border,
        segment.division.radius,
        segment.division.borderColors,
        segment.division.lines.map((line) =>
          lineFingerprint(
            line,
            activeGeneration,
            choicesClickable,
            choiceInputKind,
            animationInterval,
          ),
        ),
      ],
      segment.tooltip,
    ]),
  ]);
}

function mountPosition(
  element: HTMLElement,
  position: number | undefined,
  fontSize: number,
): void {
  if (position === undefined) return;
  element.style.position = "absolute";
  element.style.left = `${(position * fontSize) / 100}px`;
}

function mountRectangle(
  container: HTMLElement,
  spec: ConsoleRectangle,
  fontSize: number,
  lineHeight: number,
  hoverTarget: HTMLElement = container,
): void {
  const x = unit(spec.x.value, spec.x.pixels, fontSize);
  const y = unit(spec.y.value, spec.y.pixels, fontSize);
  const width = unit(spec.width.value, spec.width.pixels, fontSize);
  const height = unit(spec.height.value, spec.height.pixels, fontSize);
  const shape = document.createElement("span");
  shape.className = "console-rectangle-fill";
  shape.style.left = `${x}px`;
  shape.style.top = `${y}px`;
  shape.style.width = `${width}px`;
  shape.style.height = `${height}px`;
  shape.style.backgroundColor = rgb(spec.color);
  container.classList.add("console-rectangle");
  container.style.width = `${Math.max(0, x + width)}px`;
  container.style.height = `${lineHeight}px`;
  if (hoverTarget instanceof HTMLButtonElement) {
    hoverTarget.addEventListener("pointerenter", () => {
      shape.style.backgroundColor = rgb(spec.buttonColor);
    });
    hoverTarget.addEventListener("pointerleave", () => {
      shape.style.backgroundColor = rgb(spec.color);
    });
  }
  container.replaceChildren(shape);
}

function mountDivision(
  container: HTMLElement,
  spec: ConsoleDivision,
  context: ConsoleRenderContext,
): void {
  const { fontSize, wrapOptions } = context;
  const mixed = (length: ConsoleLength): string =>
    `${unit(length.value, length.pixels, fontSize)}px`;
  const quad = (values: readonly ConsoleLength[]): string =>
    values.map(mixed).join(" ");
  const boxWidth = (values: readonly ConsoleLength[]): number =>
    values.length >= 4
      ? unit(values[1]!.value, values[1]!.pixels, fontSize) +
        unit(values[3]!.value, values[3]!.pixels, fontSize)
      : 0;
  const boxHeight = (values: readonly ConsoleLength[]): number =>
    values.length >= 4
      ? unit(values[0]!.value, values[0]!.pixels, fontSize) +
        unit(values[2]!.value, values[2]!.pixels, fontSize)
      : 0;
  const anchor = document.createElement("span");
  const division = document.createElement("span");
  anchor.className = "console-division-anchor";
  division.className = "console-division";
  division.style.width = `${Math.max(0,
    unit(spec.width.value, spec.width.pixels, fontSize) - boxWidth(spec.margin),
  )}px`;
  division.style.height = `${Math.max(0,
    unit(spec.height.value, spec.height.pixels, fontSize) - boxHeight(spec.margin),
  )}px`;
  division.dataset.depth = String(spec.depth);
  if (spec.relative) {
    division.style.left = mixed(spec.x);
    division.style.top = mixed(spec.y);
  } else {
    division.classList.add("console-division--absolute");
    mountAbsoluteDivision(division, container, spec, fontSize);
  }
  if (spec.color !== undefined) division.style.backgroundColor = rgb(spec.color);
  if (spec.margin.length) division.style.margin = quad(spec.margin);
  if (spec.padding.length) division.style.padding = quad(spec.padding);
  if (spec.border.length) {
    division.style.borderStyle = "solid";
    division.style.borderWidth = quad(spec.border);
  }
  if (spec.radius.length) division.style.borderRadius = quad(spec.radius);
  if (spec.borderColors.length) {
    division.style.borderColor = spec.borderColors
      .map((color) => (color === undefined ? "transparent" : rgb(color)))
      .join(" ");
  }
  const innerWidth = Math.max(
    0,
    unit(spec.width.value, spec.width.pixels, fontSize) -
      boxWidth(spec.margin) - boxWidth(spec.border) - boxWidth(spec.padding),
  );
  const columnWidth = Math.max(1, wrapOptions.columnWidth ?? fontSize / 2);
  const { maxRows: _maxRows, ...divisionOptions } = wrapOptions;
  const localDivisionOptions = {
    ...divisionOptions,
    columns: Math.max(1, Math.floor(innerWidth / columnWidth)),
    columnWidth,
  };
  const divisionContext = {
    ...context,
    pinImagesToBottom: false,
    wrapOptions: localDivisionOptions,
  };
  for (const line of projectConsoleLines(spec.lines, localDivisionOptions)) {
    division.append(
      renderLine(line, divisionContext),
    );
  }
  anchor.replaceChildren(division);
  container.classList.add("console-division-segment");
  container.replaceChildren(anchor);
}

const absoluteDivisionCleanups = new WeakMap<HTMLElement, () => void>();
const absoluteDivisionLayouts = new WeakMap<HTMLElement, AbsoluteDivisionLayout>();

class AbsoluteDivisionLayout {
  readonly #entries = new Set<{ division: HTMLElement; x: number; y: number }>();
  readonly #observer: ResizeObserver | null;
  readonly #mutations: MutationObserver | null;
  #pending = false;

  constructor(readonly consoleElement: HTMLElement) {
    this.#observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(this.schedule);
    this.#mutations = typeof MutationObserver === "undefined" ? null : new MutationObserver(this.schedule);
    for (let element: HTMLElement | null = consoleElement; element; element = element.parentElement) {
      this.#observer?.observe(element);
      this.#mutations?.observe(element, { attributes: true, attributeFilter: ["class", "hidden", "style"] });
    }
    window.addEventListener("resize", this.schedule);
    window.addEventListener("scroll", this.onScroll, true);
    window.visualViewport?.addEventListener("resize", this.schedule);
    window.visualViewport?.addEventListener("scroll", this.schedule);
  }

  add(division: HTMLElement, x: number, y: number): () => void {
    const entry = { division, x, y };
    this.#entries.add(entry);
    this.schedule();
    return () => {
      this.#entries.delete(entry);
      if (this.#entries.size) return;
      this.#observer?.disconnect();
      this.#mutations?.disconnect();
      window.removeEventListener("resize", this.schedule);
      window.removeEventListener("scroll", this.onScroll, true);
      window.visualViewport?.removeEventListener("resize", this.schedule);
      window.visualViewport?.removeEventListener("scroll", this.schedule);
      absoluteDivisionLayouts.delete(this.consoleElement);
    };
  }

  readonly onScroll = (event: Event): void => {
    if (event.target instanceof Node && this.consoleElement.contains(event.target)) return;
    this.schedule();
  };

  readonly schedule = (): void => {
    if (this.#pending) return;
    this.#pending = true;
    queueMicrotask(() => {
      this.#pending = false;
      if (!this.consoleElement.isConnected || !this.#entries.size) return;
      const bounds = this.consoleElement.getBoundingClientRect();
      const left = bounds.left + this.consoleElement.clientLeft;
      const top = bounds.top + this.consoleElement.clientTop;
      const right = left + this.consoleElement.clientWidth;
      const bottom = top + this.consoleElement.clientHeight;
      for (const { division, x, y } of this.#entries) {
        division.style.left = `${left + x}px`;
        division.style.bottom = `${innerHeight - bottom + y}px`;
      }
      for (const { division } of this.#entries) {
        const rect = division.getBoundingClientRect();
        division.style.clipPath = `inset(${Math.max(0, top - rect.top)}px ${Math.max(0, rect.right - right)}px ${Math.max(0, rect.bottom - bottom)}px ${Math.max(0, left - rect.left)}px)`;
      }
    });
  };
}

function mountAbsoluteDivision(
  division: HTMLElement,
  container: HTMLElement,
  spec: ConsoleDivision,
  fontSize: number,
): void {
  const x = unit(spec.x.value, spec.x.pixels, fontSize);
  const y = unit(spec.y.value, spec.y.pixels, fontSize);
  let disposed = false;
  let teardown = (): void => undefined;
  const setup = (): void => {
    if (disposed) return;
    const consoleElement = container.closest<HTMLElement>(".console, .console-island");
    if (!consoleElement?.isConnected) return;
    let layout = absoluteDivisionLayouts.get(consoleElement);
    if (!layout) {
      layout = new AbsoluteDivisionLayout(consoleElement);
      absoluteDivisionLayouts.set(consoleElement, layout);
    }
    teardown = layout.add(division, x, y);
  };
  absoluteDivisionCleanups.set(container, () => {
    disposed = true;
    teardown();
  });
  queueMicrotask(setup);
}

function rgb(color: number): string {
  return `#${color.toString(16).padStart(6, "0")}`;
}

function mountImage(
  container: HTMLElement,
  spec: ConsoleImage,
  source: ResolvedConsoleImage,
  animationInterval: number,
  fontSize: number,
  lineHeight: number,
  token = nextImageMount(container),
  fixedLayout?: ConsoleImageLayout,
): ConsoleImageLayout | null {
  if (!imageMountCurrent(container, token)) return null;
  const layout = fixedLayout ?? consoleImageLayout(container, spec, source, fontSize, lineHeight);
  const {
    fontSize: layoutFontSize,
    lineHeight: logicalLineHeight,
    rawHeight,
    rawWidth,
    width,
    height,
  } = layout;
  const image = document.createElement("img");
  image.alt = "";
  image.draggable = false;
  image.style.position = "absolute";
  image.style.left = "0";
  image.style.top = "0";
  image.style.visibility = "hidden";
  container.style.width = `${width}px`;
  container.style.height = `${logicalLineHeight}px`;
  const choice = container instanceof HTMLButtonElement
    ? container
    : container.parentElement instanceof HTMLButtonElement
      ? container.parentElement
      : null;
  if (choice && !choice.disabled) {
    image.style.pointerEvents = "auto";
  }
  container.replaceChildren(image);
  const frames = source.frames;
  if (frames?.length) {
    const started = performance.now();
    const duration = frames.reduce((sum, frame) => sum + frame.delay, 0);
    let displayed = -1;
    const show = (): void => {
      if (imageMounts.get(container) !== token || !container.isConnected) return;
      let state = source.animationState?.();
      if (!source.animationState) {
        let elapsed = duration > 0 ? (performance.now() - started) % duration : 0;
        const index = frames.findIndex((frame) => (elapsed -= frame.delay) < 0);
        state = index < 0 ? null : { index, remaining: -elapsed };
      }
      let index = state?.index ?? 0;
      if (!Number.isInteger(index) || index < 0 || index >= frames.length) index = 0;
      if (index !== displayed) {
        const frame = frames[index];
        if (frame) setImageFrame(container, image, spec, source, frame, width, height, rawWidth, rawHeight, layoutFontSize);
        displayed = index;
      }
      if (frames.length > 1 && animationInterval > 0) {
        const remaining = state && Number.isFinite(state.remaining) ? Math.max(0, state.remaining) : animationInterval;
        const delay = Math.ceil(remaining / animationInterval) * animationInterval;
        scheduleImageFrame(container, show, Math.max(1, Math.min(0x7fff_ffff, Math.max(animationInterval, delay))));
      }
    };
    show();
    return layout;
  }
  if (source.url) {
    setImageFrame(container, image, spec, source, source, width, height, rawWidth, rawHeight, layoutFontSize);
  }
  return layout;
}

function mountImagePinned(
  container: HTMLElement,
  spec: ConsoleImage,
  source: ResolvedConsoleImage,
  animationInterval: number,
  fontSize: number,
  lineHeight: number,
  token = nextImageMount(container),
  fixedLayout?: ConsoleImageLayout,
  pinImagesToBottom = true,
): ConsoleImageLayout | null {
  const scroller = container.closest<HTMLElement>(".console");
  const pinned = pinImagesToBottom && scroller !== null && isAtBottom(scroller);
  const layout = mountImage(container, spec, source, animationInterval, fontSize, lineHeight, token, fixedLayout);
  if (pinned && scroller) {
    setScrollTop(scroller, scroller.scrollHeight);
    rememberScrollGeometry(scroller);
  }
  return layout;
}

interface ConsoleImageLayout {
  fontSize: number;
  lineHeight: number;
  rawHeight: number;
  rawWidth: number;
  width: number;
  height: number;
}

function consoleImageLayout(
  container: HTMLElement,
  spec: ConsoleImage,
  source: ResolvedConsoleImage,
  fontSizeOverride?: number,
  lineHeight?: number,
): ConsoleImageLayout {
  const fontSize = fontSizeOverride ?? (Number.parseFloat(getComputedStyle(container).fontSize) || 16);
  const computedLineHeight = Number.parseFloat(getComputedStyle(container).lineHeight);
  const resolvedLineHeight = lineHeight ?? (Number.isFinite(computedLineHeight) && computedLineHeight > 0
    ? computedLineHeight
    : fontSize * 1.25);
  const rawHeight = spec.height === 0
    ? fontSize
    : unit(spec.height, spec.heightPx, fontSize);
  const rawWidth = spec.width === 0
    ? (source.width * rawHeight) / Math.max(1, source.height)
    : unit(spec.width, spec.widthPx, fontSize);
  return {
    fontSize,
    lineHeight: resolvedLineHeight,
    rawHeight,
    rawWidth,
    width: Math.abs(rawWidth),
    height: Math.abs(rawHeight),
  };
}

interface ConsoleImageMap {
  width: number;
  height: number;
  sample(x: number, y: number, signal?: AbortSignal): number | Promise<number>;
}

async function imageMap(source: ResolvedConsoleImage): Promise<ConsoleImageMap | null> {
  if (!imageMapDimensionsAllowed(source.width, source.height)) return null;
  if (source.sampleColor) {
    return { width: source.width, height: source.height, sample: source.sampleColor };
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, source.width);
  canvas.height = Math.max(1, source.height);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  const sample = (x: number, y: number): number => {
    const [red = 0, green = 0, blue = 0] = context.getImageData(x, y, 1, 1).data;
    return red * 0x10000 + green * 0x100 + blue;
  };
  if (source.frames !== undefined || !source.url) return { width: canvas.width, height: canvas.height, sample };
  const image = new Image();
  image.src = source.url;
  try {
    await image.decode();
  } catch {
    return null;
  }
  context.drawImage(image, 0, 0, source.width, source.height);
  return { width: canvas.width, height: canvas.height, sample };
}


function imageMapDimensionsAllowed(width: number, height: number): boolean {
  return (
    Number.isSafeInteger(width) &&
    Number.isSafeInteger(height) &&
    width > 0 &&
    height > 0 &&
    width <= 4096 &&
    height <= 4096 &&
    width * height <= 4096 * 4096
  );
}

const imageMounts = new WeakMap<HTMLElement, number>();
const imageTimers = new WeakMap<HTMLElement, number>();

interface ScrollGeometry {
  readonly top: number;
  readonly height: number;
  readonly clientHeight: number;
  readonly pinned: boolean;
}

const scrollGeometry = new WeakMap<HTMLElement, ScrollGeometry>();

function setScrollTop(element: HTMLElement, value: number): void {
  element.scrollTop = value;
}

function captureScrollAnchor(element: HTMLElement): { row: Element; top: number } | null {
  const top = element.getBoundingClientRect().top;
  let low = 0;
  let high = element.children.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (element.children[mid]!.getBoundingClientRect().bottom <= top) low = mid + 1;
    else high = mid;
  }
  const row = element.children[low];
  return row ? { row, top: row.getBoundingClientRect().top } : null;
}

function restoreScrollAnchor(element: HTMLElement, anchor: { row: Element; top: number } | null): void {
  if (anchor && anchor.row.parentElement === element) {
    const delta = anchor.row.getBoundingClientRect().top - anchor.top;
    if (delta) setScrollTop(element, element.scrollTop + delta);
  }
}

function isAtBottom(element: HTMLElement): boolean {
  const gap = element.scrollHeight - element.scrollTop - element.clientHeight;
  if (gap <= 4) return true;
  const previous = scrollGeometry.get(element);
  return previous !== undefined &&
    (previous.height !== element.scrollHeight || previous.clientHeight !== element.clientHeight) &&
    (Math.abs(previous.height - element.scrollTop - previous.clientHeight) <= 4 ||
      (previous.pinned && Math.abs(previous.top - element.scrollTop) <= 4));
}

function rememberScrollGeometry(element: HTMLElement): void {
  const pinned = isAtBottom(element);
  if (pinned && element.scrollHeight - element.scrollTop - element.clientHeight > 4) return;
  scrollGeometry.set(element, {
    top: element.scrollTop,
    height: element.scrollHeight,
    clientHeight: element.clientHeight,
    pinned,
  });
}

function nextImageMount(container: HTMLElement): number {
  const timer = imageTimers.get(container);
  if (timer !== undefined) window.clearTimeout(timer);
  imageTimers.delete(container);
  const token = (imageMounts.get(container) ?? 0) + 1;
  imageMounts.set(container, token);
  return token;
}

function imageMountCurrent(container: HTMLElement, token: number): boolean {
  return imageMounts.get(container) === token && container.isConnected;
}

function scheduleImageFrame(
  container: HTMLElement,
  callback: () => void,
  delay: number,
): void {
  const timer = window.setTimeout(() => {
    imageTimers.delete(container);
    callback();
  }, delay);
  imageTimers.set(container, timer);
}

function cleanupImages(
  root: Element,
  imageMaps?: WeakMap<HTMLElement, () => Promise<ConsoleImageMap | null>>,
): void {
  const cancel = (element: Element): void => {
    if (!(element instanceof HTMLElement)) return;
    nextImageMount(element);
    imageMaps?.delete(element);
  };
  if (root.classList.contains("console-image")) cancel(root);
  for (const element of root.querySelectorAll(".console-image")) cancel(element);
}

function setImageFrame(
  container: HTMLElement,
  image: HTMLImageElement,
  spec: ConsoleImage,
  source: ResolvedConsoleImage,
  frame: ResolvedConsoleImageFrame | ResolvedConsoleImage,
  width: number,
  height: number,
  rawWidth: number,
  rawHeight: number,
  fontSize: number,
): void {
  if (!frame.url || frame.width <= 0 || frame.height <= 0) {
    image.removeAttribute("src");
    image.style.visibility = "hidden";
    return;
  }
  const placement = consoleImageFramePlacement(
    source.width,
    source.height,
    frame.x,
    frame.y,
    frame.width,
    frame.height,
    width,
    height,
    rawWidth < 0,
    rawHeight < 0,
  );
  imageMapGeometry.set(container, { placement, width: rawWidth, height: rawHeight });
  const y = unit(spec.y, spec.yPx, fontSize) + placement.y;
  const x = placement.x;
  image.src = frame.url;
  image.style.visibility = "visible";
  image.style.width = `${placement.width}px`;
  image.style.height = `${placement.height}px`;
  image.style.transform = `translate(${x}px, ${y}px) scale(${rawWidth < 0 ? -1 : 1}, ${
    rawHeight < 0 ? -1 : 1
  })`;
}

interface ConsoleImageMapGeometry {
  readonly placement: ReturnType<typeof consoleImageFramePlacement>;
  readonly width: number;
  readonly height: number;
}

const imageMapGeometry = new WeakMap<HTMLElement, ConsoleImageMapGeometry>();

function unit(value: number, pixels: boolean, fontSize: number): number {
  return pixels ? value : (value * fontSize) / 100;
}
