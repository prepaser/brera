import { displayCells } from "./console-metrics.js";
import { setConsoleChoiceIdentity } from "./console-choice-identity.js";
import { consoleFontFamily } from "./console-font-family.js";
import type { ConsoleImage, ConsoleLine, ConsoleSegment } from "./console-types.js";

export interface ConsoleWrapOptions {
  columns: number;
  buttonWrap: boolean;
  compatiLinefeedAs1739: boolean;
  maxRows?: number;
  columnWidth?: number;
  positionScale?: number;
  measureSegment?: (segment: ConsoleSegment) => number | null;
  measure?: ConsoleLayoutMeasure;
}

export interface ConsoleLayoutMeasure {
  readonly columnWidth: number;
  readonly positionScale?: number;
  readonly version: number;
  measureSegment: (segment: ConsoleSegment) => number | null;
  hasImageSize(name: string): boolean;
  setImageSize(name: string, width: number, height: number, image?: ConsoleImage): boolean;
  markImageUnavailable(name: string, image?: ConsoleImage): boolean;
  clearImageSizes(): void;
  refresh(fontsChanged?: boolean): void;
  dispose(): void;
}

const DEFAULT_MAX_ROWS = 20_000;
const MAX_MEASURE_CACHE_ENTRIES = 8_192;
const MAX_MEASURE_CACHE_BYTES = 2 * 1024 * 1024;
const MAX_MEASURE_CACHE_KEY_BYTES = 16 * 1024;
const MAX_IMAGE_SIZE_ENTRIES = 65_536;
const MAX_IMAGE_SIZE_BYTES = 8 * 1024 * 1024;
const MAX_UNAVAILABLE_IMAGE_ENTRIES = 65_536;
const MAX_UNAVAILABLE_IMAGE_BYTES = 8 * 1024 * 1024;

export function createConsoleLayoutMeasure(element: HTMLElement): ConsoleLayoutMeasure {
  const probe = document.createElement("span");
  probe.style.cssText =
    "position:fixed;left:-100000px;top:0;visibility:hidden;white-space:pre;pointer-events:none";
  document.body.append(probe);
  let base = getComputedStyle(element);
  let fontSize = Number.parseFloat(base.fontSize) || 16;
  let columnWidth = 1;
  let version = 0;
  let typography = "";
  const imageSizes = new Map<string, { width: number; height: number }>();
  const unavailableImages = new Set<string>();
  let unavailableImageBytes = 0;
  let unavailableImageSpecs = new WeakSet<ConsoleImage>();
  let hasUnavailableImageSpecs = false;
  const cache = new Map<string, number | null>();
  let cacheBytes = 0;
  let imageSizeBytes = 0;
  const unit = (value: number, pixels: boolean): number =>
    pixels ? value : (value * fontSize) / 100;
  const cacheKey = (segment: ConsoleSegment): string | null => {
    if (segment.text.length > MAX_MEASURE_CACHE_KEY_BYTES / 2) return null;
    const key = JSON.stringify([
      segment.text,
      segment.font,
      segment.style,
      segment.image,
      segment.image && unavailableImageSpecs.has(segment.image),
      segment.space,
      segment.rectangle,
      segment.division && [
        segment.division.x,
        segment.division.width,
        segment.division.height,
      ],
    ]);
    return key.length * 2 <= MAX_MEASURE_CACHE_KEY_BYTES ? key : null;
  };
  const measureSegment = (segment: ConsoleSegment): number | null => {
    const key = cacheKey(segment);
    if (key !== null) {
      const cached = cache.get(key);
      if (cached !== undefined || cache.has(key)) {
        if (segment.image?.width === 0) getImageSize(segment.image.source);
        cache.delete(key);
        cache.set(key, cached ?? null);
        return cached ?? null;
      }
    }
    let result: number | null;
    if (segment.space) return unit(segment.space.value, segment.space.pixels);
    if (segment.image) {
      if (
        unavailableImages.has(segment.image.source) ||
        unavailableImageSpecs.has(segment.image)
      ) {
        const { image: _image, ...textSegment } = segment;
        result = measureSegment(textSegment);
        if (key !== null) cacheSet(key, result);
        return result;
      }
      if (segment.image.width !== 0) {
        result = Math.abs(unit(segment.image.width, segment.image.widthPx));
      } else {
        const source = getImageSize(segment.image.source);
        if (!source || source.width <= 0 || source.height <= 0) result = null;
        else {
          const height = segment.image.height === 0
            ? fontSize
            : unit(segment.image.height, segment.image.heightPx);
          result = (source.width * Math.abs(height)) / source.height;
        }
      }
      if (key !== null) cacheSet(key, result);
      return result;
    }
    if (segment.rectangle) {
      result = Math.max(
        0,
        unit(segment.rectangle.x.value, segment.rectangle.x.pixels) +
          unit(segment.rectangle.width.value, segment.rectangle.width.pixels),
      );
      if (key !== null) cacheSet(key, result);
      return result;
    }
    if (segment.division) {
      result = 0;
      if (key !== null) cacheSet(key, result);
      return result;
    }
    probe.style.font = base.font;
    probe.style.letterSpacing = base.letterSpacing;
    if (segment.font) {
      probe.style.fontFamily = consoleFontFamily(segment.font);
    }
    if (segment.style !== undefined) {
      probe.style.fontWeight = segment.style & 1 ? "700" : base.fontWeight;
      probe.style.fontStyle = segment.style & 2 ? "italic" : base.fontStyle;
    }
    probe.textContent = segment.text;
    result = probe.getBoundingClientRect().width;
    if (key !== null) cacheSet(key, result);
    return result;
  };
  const cacheSet = (key: string, value: number | null): void => {
    const bytes = key.length * 2 + 16;
    if (bytes > MAX_MEASURE_CACHE_BYTES) return;
    const previous = cache.get(key);
    if (previous !== undefined || cache.has(key)) {
      cache.delete(key);
      cacheBytes -= bytes;
    }
    while (
      cache.size >= MAX_MEASURE_CACHE_ENTRIES ||
      cacheBytes + bytes > MAX_MEASURE_CACHE_BYTES
    ) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
      cacheBytes -= oldest.length * 2 + 16;
    }
    cache.set(key, value);
    cacheBytes += bytes;
  };
  const refresh = (fontsChanged = false): void => {
    base = getComputedStyle(element);
    fontSize = Number.parseFloat(base.fontSize) || 16;
    const fontOverride = base.getPropertyValue("--brera-font-override").trim();
    const fontForce = base.getPropertyValue("--brera-font-force").trim();
    const nextTypography = JSON.stringify([base.font, base.fontStyle, base.fontWeight, base.letterSpacing, fontSize, fontOverride, fontForce]);
    if (!fontsChanged && nextTypography === typography) return;
    typography = nextTypography;
    probe.style.font = base.font;
    probe.style.letterSpacing = base.letterSpacing;
    if (fontOverride) probe.style.setProperty("--brera-font-override", fontOverride);
    else probe.style.removeProperty("--brera-font-override");
    if (fontForce) probe.style.setProperty("--brera-font-force", fontForce);
    else probe.style.removeProperty("--brera-font-force");
    probe.textContent = "-";
    columnWidth = Math.max(1, probe.getBoundingClientRect().width);
    cache.clear();
    cacheBytes = 0;
    version += 1;
  };
  const getImageSize = (name: string): { width: number; height: number } | undefined => {
    const value = imageSizes.get(name);
    if (value === undefined) return undefined;
    imageSizes.delete(name);
    imageSizes.set(name, value);
    return value;
  };
  const hasImageSize = (name: string): boolean => imageSizes.has(name);
  const setImageSize = (
    name: string,
    width: number,
    height: number,
    image?: ConsoleImage,
  ): boolean => {
    if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return false;
    const nameAvailable = unavailableImages.delete(name);
    if (nameAvailable) unavailableImageBytes -= imageSizeCost(name);
    const specAvailable = image !== undefined && unavailableImageSpecs.delete(image);
    const previous = imageSizes.get(name);
    if (previous?.width === width && previous.height === height) {
      if (!nameAvailable && !specAvailable) return false;
      cache.clear();
      cacheBytes = 0;
      version += 1;
      return true;
    }
    if (previous) {
      imageSizes.delete(name);
      imageSizeBytes -= imageSizeCost(name);
    }
    const bytes = imageSizeCost(name);
    if (bytes <= MAX_IMAGE_SIZE_BYTES) {
      while (
        imageSizes.size >= MAX_IMAGE_SIZE_ENTRIES ||
        imageSizeBytes + bytes > MAX_IMAGE_SIZE_BYTES
      ) {
        const oldest = imageSizes.keys().next().value;
        if (oldest === undefined) break;
        imageSizes.delete(oldest);
        imageSizeBytes -= imageSizeCost(oldest);
      }
      imageSizes.set(name, { width, height });
      imageSizeBytes += bytes;
    }
    cache.clear();
    cacheBytes = 0;
    version += 1;
    return true;
  };
  const markImageUnavailable = (name: string, image?: ConsoleImage): boolean => {
    const alreadyUnavailable = unavailableImages.has(name) ||
      (image !== undefined && unavailableImageSpecs.has(image));
    if (image) {
      unavailableImageSpecs.add(image);
      hasUnavailableImageSpecs = true;
    }
    if (alreadyUnavailable) return false;
    unavailableImages.add(name);
    unavailableImageBytes += imageSizeCost(name);
    while (
      unavailableImages.size > MAX_UNAVAILABLE_IMAGE_ENTRIES ||
      unavailableImageBytes > MAX_UNAVAILABLE_IMAGE_BYTES
    ) {
      const oldest = unavailableImages.values().next().value;
      if (oldest === undefined) break;
      unavailableImages.delete(oldest);
      unavailableImageBytes -= imageSizeCost(oldest);
    }
    const previous = imageSizes.get(name);
    if (previous) {
      imageSizes.delete(name);
      imageSizeBytes -= imageSizeCost(name);
    }
    cache.clear();
    cacheBytes = 0;
    version += 1;
    return true;
  };
  const clearImageSizes = (): void => {
    if (imageSizes.size === 0 && unavailableImages.size === 0 && !hasUnavailableImageSpecs) return;
    imageSizes.clear();
    imageSizeBytes = 0;
    unavailableImages.clear();
    unavailableImageBytes = 0;
    unavailableImageSpecs = new WeakSet<ConsoleImage>();
    hasUnavailableImageSpecs = false;
    cache.clear();
    cacheBytes = 0;
    version += 1;
  };
  refresh();
  return {
    get columnWidth() { return columnWidth; },
    get positionScale() { return fontSize / 100; },
    get version() { return version; },
    measureSegment,
    hasImageSize,
    setImageSize,
    markImageUnavailable,
    clearImageSizes,
    refresh,
    dispose: () => probe.remove(),
  };
}

function imageSizeCost(name: string): number {
  return name.length * 2 + 64;
}

export function projectConsoleLines(
  lines: readonly ConsoleLine[],
  options: ConsoleWrapOptions,
): ConsoleLine[] {
  const limit = Math.min(options.maxRows ?? DEFAULT_MAX_ROWS, DEFAULT_MAX_ROWS);
  if (limit <= 0) return [];
  const wrapOptions = options.maxRows !== undefined && options.maxRows > DEFAULT_MAX_ROWS
    ? { ...options, maxRows: DEFAULT_MAX_ROWS }
    : options;
  const chunks: ConsoleLine[][] = [];
  let count = 0;
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const wrapped = wrapLine(lines[index]!, wrapOptions);
    chunks.push(wrapped);
    count += wrapped.length;
    if (count >= limit) break;
  }
  const rows = chunks.reverse().flat();
  return rows.length <= limit ? rows : rows.slice(-limit);
}

export function projectConsoleLineForOutput(
  line: ConsoleLine,
  options: ConsoleWrapOptions,
  append: (row: ConsoleLine) => void,
): ConsoleLine[] {
  return wrapLine(line, options, append);
}

// A column can span multiple buttons. Keep the logical line intact for later font changes.
function fitColumns(line: ConsoleLine, measure: ConsoleLayoutMeasure["measureSegment"]): ConsoleLine {
  const source = line.segments;
  let fitted: ConsoleSegment[] | undefined;
  for (let i = 0; i < source.length; i++) {
    const column = source[i]!.column;
    if (!column) continue;
    const { length, padding, cells, right } = column;
    const start = i;
    let size = source[i]!.text.length;
    while (size < length && i + 1 < source.length && !source[i + 1]!.column) {
      size += source[++i]!.text.length;
    }
    if (size !== length) continue;
    const edge = right ? start : i;
    const segment = source[edge]!;
    if (padding > segment.text.length) continue;
    let target = measure({ text: " ".repeat(cells) });
    if (target === null) continue;
    for (let j = start; j <= i; j++) {
      if (j !== edge) target -= measure(source[j]!) ?? 0;
    }
    const current = measure(segment);
    if (current === null || Math.abs(current - target) < 1 / 32) continue;
    const space = measure({ ...segment, text: " " });
    if (!space) continue;
    const body = right ? segment.text.slice(padding) : segment.text.slice(0, segment.text.length - padding);
    const count = Math.max(0, Math.min(cells, padding + Math.floor((target - current + 1 / 32) / space)));
    const spaces = " ".repeat(count);
    const adjusted = { ...segment, text: right ? spaces + body : body + spaces };
    // Proportional faces can leave a fraction of a space inside the cell.
    const remainder = target - (measure(adjusted) ?? current);
    if (remainder > 0) adjusted.columnInset = right ? -remainder : remainder;
    setConsoleChoiceIdentity(adjusted, segment);
    fitted ??= source.slice();
    fitted[edge] = adjusted;
  }
  return fitted ? { ...line, segments: fitted, text: fitted.map(s => s.text).join("") } : line;
}

function wrapLine(line: ConsoleLine, options: ConsoleWrapOptions, append?: (row: ConsoleLine) => void): ConsoleLine[] {
  const groups = new Map<number, ConsoleSegment>();
  for (const segment of line.segments) {
    if (segment.input === undefined || segment.buttonGroup === undefined) continue;
    const first = groups.get(segment.buttonGroup);
    if (first) setConsoleChoiceIdentity(segment, first);
    else groups.set(segment.buttonGroup, segment);
  }
  if (options.measureSegment) line = fitColumns(line, options.measureSegment);
  if (line.noBreak || line.single || options.columns <= 0) return [line];
  if (line.segments.some((segment) => segment.image || segment.rectangle || segment.division || segment.space)) {
    if (!options.measureSegment) return [line];
    if (append && line.segments.some((segment) =>
      (segment.image || segment.rectangle || segment.division || segment.space) &&
      segmentCells(segment, options) === null,
    )) return [line];
  }
  const maxWidth = options.measureSegment
    ? options.columns * Math.max(1, options.columnWidth ?? 1)
    : options.columns;
  const rowLimit = options.maxRows ?? DEFAULT_MAX_ROWS;
  const rows: ConsoleLine[] = [];
  let segments: ConsoleSegment[] = [];
  let width = 0;
  let hasContent = false;
  let rowOffset = 0;
  let rowCount = 0;
  const flush = (): void => {
    if (!segments.length) return;
    const row: ConsoleLine = {
      ...line,
      id: physicalId(line.id, rowCount++),
      text: segments.map((segment) => segment.text).join(""),
      segments,
    };
    if (append) append(row);
    else if (rows.length < rowLimit) rows.push(row);
    else {
      rows[rowOffset] = row;
      rowOffset = (rowOffset + 1) % rowLimit;
    }
    segments = [];
    width = 0;
    hasContent = false;
  };
  for (const item of lineItems(line.segments)) {
    const widths = item.segments.map((segment) => segmentCells(segment, options));
    if (widths.some((width) => width === null)) return [line];
    const itemWidth = widths.reduce<number>((total, width) => total + (width ?? 0), 0);
    const isButton = item.segments.some((segment) => segment.input !== undefined);
    const position = positionPixels(item.segments[0]?.position, options);
    const splitAllowed =
      !hasContent || !options.buttonWrap || (!isButton && !options.compatiLinefeedAs1739);
    if (itemWidth === 0) {
      segments.push(...item.segments);
      hasContent = true;
      continue;
    }
    const itemStart = position ?? width;
    if (hasContent && itemStart + itemWidth > maxWidth && !splitAllowed) {
      flush();
    }
    const start = position ?? width;
    const end = start + itemWidth;
    if (end <= maxWidth || !splitAllowed && !hasContent) {
      segments.push(...item.segments);
      width = position === undefined ? end : Math.max(width, end);
      hasContent = true;
      continue;
    }
    if (!splitAllowed) {
      flush();
      segments.push(...item.segments);
      width = position === undefined ? end : Math.max(width, end);
      hasContent = true;
      continue;
    }
    for (const segment of item.segments) {
      const segmentWidth = segmentCells(segment, options);
      if (segmentWidth === null) return [line];
      const segmentStart = positionPixels(segment.position, options) ?? width;
      const segmentEnd = segmentStart + segmentWidth;
      if (segmentWidth === 0) {
        segments.push(segment);
        hasContent = true;
        continue;
      }
      if (segmentEnd <= maxWidth) {
        segments.push(segment);
        width = segment.position === undefined ? segmentEnd : Math.max(width, segmentEnd);
        hasContent = true;
        continue;
      }
      if (segment.text.length === 0 || segment.image || segment.rectangle || segment.division) {
        if (hasContent) flush();
        segments.push(segment);
        width = segment.position === undefined
          ? segmentWidth
          : Math.max(width, segmentStart + segmentWidth);
        hasContent = true;
        continue;
      }
      const { columnInset = 0, ...content } = segment;
      const iterator = graphemes(segment.text)[Symbol.iterator]();
      let next = iterator.next();
      let piece = "";
      let pieceWidth = 0;
      let pieceStart = positionPixels(segment.position, options) ?? width;
      let leading = Math.min(0, columnInset);
      while (!next.done) {
        const character = next.value;
        let characterWidth = segmentCells({ ...content, text: character }, options);
        if (characterWidth === null) return [line];
        next = iterator.next();
        if (!piece) characterWidth -= leading;
        if (next.done) characterWidth += Math.max(0, columnInset);
        if (piece && pieceWidth + characterWidth > Math.max(1, maxWidth - pieceStart)) {
          const part = { ...content, text: piece, columnInset: leading };
          leading = 0;
          setConsoleChoiceIdentity(part, segment);
          segments.push(part);
          width = Math.max(width, pieceStart + pieceWidth);
          hasContent = true;
          piece = "";
          pieceWidth = 0;
          flush();
          pieceStart = positionPixels(segment.position, options) ?? width;
        } else if (!piece && hasContent && segment.position === undefined && width + characterWidth > maxWidth) {
          flush();
          pieceStart = 0;
        }
        piece += character;
        pieceWidth += characterWidth;
      }
      if (piece) {
        const part = { ...content, text: piece, columnInset: leading || Math.max(0, columnInset) };
        setConsoleChoiceIdentity(part, segment);
        segments.push(part);
        width = Math.max(width, pieceStart + pieceWidth);
        hasContent = true;
      }
    }
  }
  flush();
  if (append) return rowCount ? [] : [line];
  if (rowOffset > 0) return [...rows.slice(rowOffset), ...rows.slice(0, rowOffset)];
  return rows.length ? rows : [line];
}

function positionPixels(
  position: number | undefined,
  options: ConsoleWrapOptions,
): number | undefined {
  if (position === undefined) return undefined;
  const scale = options.positionScale ?? options.measure?.positionScale ?? 1;
  return Number.isFinite(scale) ? position * scale : position;
}

function lineItems(segments: readonly ConsoleSegment[]): { segments: ConsoleSegment[] }[] {
  const items: { segments: ConsoleSegment[] }[] = [];
  for (const segment of segments) {
    const previous = items.at(-1);
    if (segment.buttonGroup !== undefined && previous?.segments[0]?.buttonGroup === segment.buttonGroup) {
      previous.segments.push(segment);
    } else {
      items.push({ segments: [segment] });
    }
  }
  return items;
}

function segmentCells(segment: ConsoleSegment, options: ConsoleWrapOptions): number | null {
  if (options.measureSegment) {
    const width = options.measureSegment(segment);
    return width === null ? null : width + Math.abs(segment.columnInset ?? 0);
  }
  if (segment.image || segment.rectangle || segment.division || segment.space) return null;
  return displayCells(segment.text);
}

let graphemeSegmenter: Intl.Segmenter | null | undefined;

function* graphemes(value: string): IterableIterator<string> {
  if (graphemeSegmenter === undefined) {
    graphemeSegmenter = typeof Intl.Segmenter === "function"
      ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
      : null;
  }
  if (graphemeSegmenter) {
    for (const { segment } of graphemeSegmenter.segment(value)) yield segment;
    return;
  }
  let index = 0;
  while (index < value.length) {
    const point = value.codePointAt(index)!;
    const character = String.fromCodePoint(point);
    yield character;
    index += character.length;
  }
}

function physicalId(id: number, row: number): number {
  return row === 0 ? id : -((Math.abs(id) + 1) * 1_000_000 + row);
}
