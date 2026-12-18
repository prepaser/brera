export interface ConsoleViewport {
  sync(fontsChanged?: boolean): void;
  dispose(): void;
}

export function observeConsoleViewport(
  element: HTMLElement,
  onColumns: (columns: number, size: string, expandRule: (pattern: string) => string, fontsChanged: boolean) => void,
): ConsoleViewport {
  const measure = textMeasurer(element);
  const sync = (fontsChanged = false) => {
    const style = getComputedStyle(element);
    const sized = element.classList.contains("emuera-sized");
    const borderWidth = cssPixels(style.borderLeftWidth) + cssPixels(style.borderRightWidth);
    const scrollbarWidth = Math.max(0, element.offsetWidth - element.clientWidth - borderWidth);
    if (sized && scrollbarWidth > 0) {
      element.style.setProperty("--emuera-scrollbar-width", `${scrollbarWidth}px`);
    } else {
      element.style.removeProperty("--emuera-scrollbar-width");
    }
    const width =
      element.clientWidth - cssPixels(style.paddingLeft) - cssPixels(style.paddingRight);
    const fontSize = cssPixels(style.fontSize);
    const drawableWidth = Math.max(
      1,
      width - (sized ? Math.max(2, Math.floor(fontSize / 6)) : 0),
    );
    const expandRule = (pattern: string) => fitPattern(pattern, drawableWidth, measure);
    const columns = Math.max(1, expandRule("-").length);
    const size = `${Math.round(width)}×${element.clientHeight} · ${columns} cols`;
    element.dataset.consoleColumns = String(columns);
    element.dataset.consoleSize = size;
    onColumns(columns, size, expandRule, fontsChanged);
  };
  const observer = new ResizeObserver(() => sync());
  observer.observe(element);
  const fontsLoaded = () => sync(true);
  document.fonts.addEventListener("loadingdone", fontsLoaded);
  sync();
  return {
    sync,
    dispose: () => {
      observer.disconnect();
      document.fonts.removeEventListener("loadingdone", fontsLoaded);
      measure.dispose();
    },
  };
}

interface TextMeasurer {
  (text: string): number;
  dispose(): void;
}

function textMeasurer(element: HTMLElement): TextMeasurer {
  const sample = document.createElement("span");
  sample.style.cssText =
    "position:fixed;left:-100000px;top:0;visibility:hidden;white-space:pre;pointer-events:none";
  document.body.append(sample);
  const measure = ((text: string) => {
    const style = getComputedStyle(element);
    sample.style.font = style.font;
    sample.style.letterSpacing = style.letterSpacing;
    sample.textContent = text;
    return sample.getBoundingClientRect().width;
  }) as TextMeasurer;
  measure.dispose = () => sample.remove();
  return measure;
}

const MAX_RULE_GRAPHEMES = 1_048_576;

function fitPattern(pattern: string, width: number, measure: (text: string) => number): string {
  if (!pattern) return "";
  const patternWidth = measure(pattern);
  if (patternWidth <= 0) return "";
  const { graphemes, complete } = splitGraphemes(pattern);
  if (!graphemes.length) return "";
  const prefix = (count: number): string => {
    if (!complete) return graphemes.slice(0, count).join("");
    const repeats = Math.floor(count / graphemes.length);
    const remainder = count % graphemes.length;
    return pattern.repeat(repeats) + graphemes.slice(0, remainder).join("");
  };
  let low = patternWidth <= width ? graphemes.length : 0;
  if (!complete) {
    if (low === graphemes.length) return prefix(low);
  }
  let high = low === 0
    ? graphemes.length
    : Math.min(MAX_RULE_GRAPHEMES, low * 2);
  while (high < MAX_RULE_GRAPHEMES && measure(prefix(high)) <= width) {
    low = high;
    high = Math.min(MAX_RULE_GRAPHEMES, high * 2);
  }
  if (measure(prefix(high)) <= width) return prefix(high);
  while (low + 1 < high) {
    const middle = low + Math.floor((high - low) / 2);
    if (measure(prefix(middle)) <= width) low = middle;
    else high = middle;
  }
  return prefix(low);
}

function splitGraphemes(pattern: string): { graphemes: string[]; complete: boolean } {
  const graphemes: string[] = [];
  for (const { segment } of new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(
    pattern,
  )) {
    if (graphemes.length >= MAX_RULE_GRAPHEMES) {
      return { graphemes, complete: false };
    }
    graphemes.push(segment);
  }
  return { graphemes, complete: true };
}

function cssPixels(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}
