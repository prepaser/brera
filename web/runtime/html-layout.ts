import { consoleFontFamily } from "./console-font-family.js";
import { abortableHostWait } from "./runtime-helpers.js";

export type HtmlLayoutOperation = "length" | "lines" | "substring";

export interface HtmlLayoutResult {
  integer: number;
  strings: string[];
}

export interface HtmlLayoutImage {
  width: number;
  height: number;
}

const DEFAULT_FOCUS_COLOR = 0xffff00;

interface OpenTag {
  name: string;
  opening: string;
  closing: string;
}

export class HtmlLayoutService {
  readonly #console: HTMLElement;
  readonly #probe: HTMLSpanElement;
  readonly #resolveImage: ((name: string) => Promise<HtmlLayoutImage | null>) | undefined;

  constructor(
    consoleElement: HTMLElement,
    resolveImage?: (name: string) => Promise<HtmlLayoutImage | null>,
  ) {
    this.#console = consoleElement;
    this.#resolveImage = resolveImage;
    this.#probe = document.createElement("span");
    this.#probe.className = "brera-html-layout-probe";
    this.#probe.style.cssText =
      "position:fixed;left:-100000px;top:0;display:inline-block;width:max-content;" +
      "visibility:hidden;pointer-events:none;white-space:pre;";
    document.body.append(this.#probe);
  }

  async layout(
    html: string,
    operation: HtmlLayoutOperation,
    argument: bigint | number,
    focusColor = DEFAULT_FOCUS_COLOR,
    signal?: AbortSignal,
  ): Promise<HtmlLayoutResult> {
    signal?.throwIfAborted();
    validateHtml(html);
    const images = await abortableHostWait(this.resolveImages(
      html,
      operation === "length" || operation === "substring",
    ), signal);
    signal?.throwIfAborted();
    if (operation === "length") {
      const pixels = this.measure(html, images, focusColor);
      const fontSize = this.fontSize();
      return {
        integer: Number(argument) === 0 ? Math.ceil((2 * pixels) / fontSize) : pixels,
        strings: [],
      };
    }
    const width = Number(BigInt.asIntN(32, BigInt(argument)));
    if (width <= 0) throw new Error(`${operation} width must be positive`);
    if (operation === "substring") {
      return { integer: 0, strings: this.substring(html, width, images, focusColor) };
    }
    if (!html) return { integer: 0, strings: [] };
    let rest = html;
    let count = 0;
    while (rest) {
      const [, next] = this.substring(rest, width, images, focusColor);
      if (next.length >= rest.length) {
        throw new Error("HTML_STRINGLINES did not consume input");
      }
      rest = next;
      count++;
    }
    return { integer: count, strings: [] };
  }

  dispose(): void {
    this.#probe.remove();
  }

  private measure(
    html: string,
    images: ReadonlyMap<string, HtmlLayoutImage>,
    focusColor?: number,
    unclamped = false,
  ): number {
    const normalized = normalizeEraAttributeEscapes(html);
    const document_ = new DOMParser().parseFromString(`<body>${normalized}</body>`, "text/html");
    this.#probe.replaceChildren();
    copyComputedFont(this.#console, this.#probe);
    const content = document.createElement("span");
    content.style.display = "inline-block";
    this.#probe.append(content);
    let nobr = false;
    for (const node of document_.body.childNodes) {
      const result = appendMeasuredNode(
        node,
        content,
        images,
        this.fontSize(),
        this.#console,
        focusColor,
      );
      nobr ||= result.nobr;
      if (result.break) break;
    }
    const width = Math.ceil(content.getBoundingClientRect().width);
    return nobr || unclamped ? width : Math.min(width, this.#console.clientWidth);
  }

  private fontSize(): number {
    return Number.parseFloat(getComputedStyle(this.#console).fontSize) || 16;
  }

  private async resolveImages(
    html: string,
    firstLineOnly: boolean,
  ): Promise<ReadonlyMap<string, HtmlLayoutImage>> {
    const normalized = normalizeEraAttributeEscapes(html);
    const document_ = new DOMParser().parseFromString(`<body>${normalized}</body>`, "text/html");
    const names = new Set<string>();
    for (const element of document_.body.querySelectorAll("br,img[src]")) {
      if (firstLineOnly && element.localName === "br") break;
      if (element.localName !== "img") continue;
      const name = element.getAttribute("src") ?? "";
      if (name) names.add(name);
    }
    if (!names.size) return new Map();
    const images = new Map<string, HtmlLayoutImage>();
    await Promise.all(
      [...names].map(async (name) => {
        const image = await this.#resolveImage?.(name);
        if (image && image.width > 0 && image.height > 0) images.set(name, image);
      }),
    );
    return images;
  }

  private substring(
    source: string,
    columns: number,
    images: ReadonlyMap<string, HtmlLayoutImage>,
    focusColor?: number,
  ): [string, string] {
    const html = decodeHtmlEntities(source);
    const begin: OpenTag[] = [];
    const end: OpenTag[] = [];
    let budget = (columns * this.fontSize()) / 2;
    let last = 0;
    let breakEnd = -1;
    let content = false;

    while (true) {
      let found = html.indexOf("<", last);
      if (found !== last) {
        const suffix = [...end]
          .reverse()
          .map((tag) => tag.closing)
          .join("");
        const text = html.slice(last, found < 0 ? html.length : found);
        const consumed = this.fitText(
          html.slice(0, last),
          suffix,
          text,
          budget,
          images,
          !content,
          focusColor,
        );
        budget -= consumed.width;
        last += consumed.length + 1;
        if (consumed.length > 0) content = true;
        if (found < 0 || consumed.length < text.length) break;
      } else {
        last++;
      }

      if (html.startsWith("!--", last)) {
        const end = html.indexOf("-->", last + 3);
        last = end < 0 ? html.length + 1 : end + 3;
        continue;
      }
      found = tagEnd(html, last);
      if (found <= 0) break;
      if (html[last] === "/") {
        const name = tagName(html.slice(last + 1, found));
        const index = name
          ? begin.map((tag) => tag.name).lastIndexOf(name)
          : -1;
        if (index >= 0) {
          begin.splice(index, 1);
          end.splice(index, 1);
        }
      } else {
        const name = tagName(html.slice(last, found));
        if (name === "br") {
          breakEnd = found + 1;
          break;
        }
        if (name === "img" || name === "shape") {
          const tag = html.slice(last - 1, found + 1);
          const prefix = html.slice(0, last - 1);
          const suffix = [...end]
            .reverse()
            .map((tag) => tag.closing)
            .join("");
          const baseline = this.measure(prefix + suffix, images, focusColor, true);
          const width = this.measure(prefix + tag + suffix, images, focusColor, true) - baseline;
          if (budget - width < 0 && content) break;
          budget -= width;
          content = true;
        } else {
          const tag = {
            name,
            opening: `<${html.slice(last, found)}>`,
            closing: `</${name}>`,
          };
          begin.push(tag);
          end.push(tag);
        }
      }
      last = found + 1;
    }

    if (last === 0) return ["", html];
    let head = html.slice(0, last - 1);
    for (let index = end.length - 1; index >= 0; index--) {
      head += end[index]?.closing ?? "";
    }
    let tail = html.slice(breakEnd >= 0 ? breakEnd : last - 1);
    for (let index = begin.length - 1; index >= 0; index--) {
      tail = (begin[index]?.opening ?? "") + tail;
    }
    return [head, tail];
  }

  private fitText(
    prefix: string,
    suffix: string,
    text: string,
    budget: number,
    images: ReadonlyMap<string, HtmlLayoutImage>,
    allowOversizedFirst: boolean,
    focusColor?: number,
  ): { length: number; width: number } {
    let width = 0;
    let index = 0;
    const baseline = this.measure(prefix + suffix, images, focusColor, true);
    for (; index < text.length;) {
      const token = htmlToken(text, index);
      const nextIndex = index + token.length;
      const next = this.measure(
        prefix + text.slice(0, nextIndex) + suffix,
        images,
        focusColor,
        true,
      ) - baseline;
      if (next > budget && (!allowOversizedFirst || index > 0)) break;
      width = next;
      index = nextIndex;
    }
    return { length: index, width };
  }
}

function decodeHtmlEntities(value: string): string {
  return value.replace(/&(?:amp|gt|lt|quot|apos|nbsp|#\d+|#x[\da-f]+);/giu, (entity) => {
    const lower = entity.toLowerCase();
    const named: Record<string, string> = {
      "&amp;": "&",
      "&gt;": ">",
      "&lt;": "<",
      "&quot;": '"',
      "&apos;": "'",
      "&nbsp;": " ",
    };
    const replacement = named[lower];
    if (replacement !== undefined) return replacement;
    const hexadecimal = lower.startsWith("&#x");
    const digits = lower.slice(hexadecimal ? 3 : 2, -1);
    const codePoint = Number.parseInt(digits, hexadecimal ? 16 : 10);
    return Number.isSafeInteger(codePoint) && codePoint >= 0 && codePoint <= 0xffff
      ? String.fromCodePoint(codePoint)
      : entity;
  });
}

const MEASUREMENT_TAGS = new Set([
  "b", "br", "button", "clearbutton", "div", "font", "i", "img", "nobr", "nonbutton",
  "p", "s", "shape", "u",
]);

function validateHtml(value: string): void {
  const normalized = normalizeEraAttributeEscapes(value);
  let index = 0;
  while (index < normalized.length) {
    if (normalized.startsWith("<!--", index)) {
      const end = normalized.indexOf("-->", index + 4);
      if (end < 0) throw new Error("HTML comment is not terminated");
      index = end + 3;
      continue;
    }
    const character = normalized[index];
    if (character === "&") {
      index = validateEntityAt(normalized, index);
      continue;
    }
    if (character !== "<") {
      index++;
      continue;
    }
    const end = tagEnd(normalized, index + 1);
    if (end < 0) throw new Error("HTML tag is not terminated");
    const body = normalized.slice(index + 1, end);
    validateEntities(normalized, index + 1, end);
    const closing = body.startsWith("/");
    const name = tagName(closing ? body.slice(1) : body);
    if (!MEASUREMENT_TAGS.has(name)) {
      throw new Error(`Unsupported HTML tag: ${name || "<"}`);
    }
    index = end + 1;
  }

  validateMeasurementAttributes(normalized);
}

function validateEntities(value: string, start: number, end: number): void {
  for (let index = start; index < end;) {
    const found = value.indexOf("&", index);
    if (found < 0 || found >= end) return;
    const semi = value.indexOf(";", found + 1);
    if (semi < 0 || semi >= end) throw new Error("HTML character reference is missing a semicolon");
    validateEntityAt(value, found);
    index = semi + 1;
  }
}

function validateEntityAt(value: string, start: number): number {
  const end = value.indexOf(";", start + 1);
  if (end < 0) throw new Error("HTML character reference is missing a semicolon");
  const entity = value.slice(start, end + 1);
  const match = entity.match(/^&(amp|gt|lt|quot|apos|nbsp|#\d+|#x[\da-f]+);$/i);
  if (!match) throw new Error(`Invalid HTML character reference: ${entity}`);
  if (!match[1]?.startsWith("#")) return end + 1;
  const hexadecimal = match[1].startsWith("#x") || match[1].startsWith("#X");
  const digits = match[1].slice(hexadecimal ? 2 : 1);
  const codePoint = Number.parseInt(digits, hexadecimal ? 16 : 10);
  if (!Number.isSafeInteger(codePoint) || codePoint < 0 || codePoint > 0xffff) {
    throw new Error(`HTML character reference is out of range: ${entity}`);
  }
  return end + 1;
}

function validateMeasurementAttributes(value: string): void {
  const parsed = new DOMParser().parseFromString(`<body>${value}</body>`, "text/html");
  for (const element of parsed.body.querySelectorAll("img")) {
    for (const name of ["height", "width", "ypos"]) {
      const attribute = element.getAttribute(name);
      if (attribute !== null) validateMixedAttribute(attribute, "img", name);
    }
  }
  for (const element of parsed.body.querySelectorAll("shape")) {
    const attribute = element.getAttribute("param");
    if (attribute === null) continue;
    for (const value of attribute.split(",")) validateMixedAttribute(value.trim(), "shape", "param");
  }
}

function validateMixedAttribute(value: string, tag: string, name: string): void {
  if (parseMixedLength(value) === null) {
    throw new Error(`<${tag}> ${name} attribute is not numeric: ${value}`);
  }
}

function parseMixedLength(value: string): { number: number; pixels: boolean } | null {
  const pixels = value.toLowerCase().endsWith("px");
  const numeric = pixels ? value.slice(0, -2) : value;
  const trimmed = numeric.trim();
  if (!/^[+-]?\d+$/.test(trimmed)) return null;
  const number = Number(trimmed);
  if (!Number.isSafeInteger(number) || number < -2147483648 || number > 2147483647) {
    return null;
  }
  return { number, pixels };
}

function normalizeEraAttributeEscapes(value: string): string {
  let result = "";
  let index = 0;
  while (index < value.length) {
    const open = value.indexOf("<", index);
    if (open < 0) {
      result += value.slice(index);
      break;
    }
    result += value.slice(index, open);
    if (value.startsWith("<!--", open)) {
      const end = value.indexOf("-->", open + 4);
      if (end < 0) {
        result += value.slice(open);
        break;
      }
      result += value.slice(open, end + 3);
      index = end + 3;
      continue;
    }
    const end = tagEnd(value, open + 1);
    if (end < 0) {
      result += value.slice(open);
      break;
    }
    result += normalizeEraTag(value.slice(open, end + 1));
    index = end + 1;
  }
  return result;
}

function normalizeEraTag(value: string): string {
  if (value.startsWith("<!--")) return value;
  let result = "";
  let quote = "";
  let escaped = false;
  for (let index = 0; index < value.length; index += 1) {
    const character = value[index] ?? "";
    if (escaped) {
      escaped = false;
      switch (character) {
        case "s": result += " "; break;
        case "S": result += "\u3000"; break;
        case "t": result += "\t"; break;
        case "n": result += "\n"; break;
        case "\n": break;
        default: result += normalizedAttributeCharacter(character, quote); break;
      }
      continue;
    }
    if (quote && character === "\\") {
      escaped = true;
      continue;
    }
    if (quote) {
      if (character === quote) quote = "";
    } else if (character === "\"" || character === "'") {
      quote = character;
    }
    result += character;
  }
  if (escaped) result += "\\";
  return result;
}

function normalizedAttributeCharacter(value: string, quote: string): string {
  if (value === "&") return "&";
  if (value === "<") return "&lt;";
  if (value === ">") return "&gt;";
  if (value === "'") return quote === "'" ? "&apos;" : value;
  if (value === "\"") return quote === "\"" ? "&quot;" : value;
  return value;
}

function copyComputedFont(source: HTMLElement, target: HTMLElement): void {
  const style = getComputedStyle(source);
  target.style.fontFamily = style.fontFamily;
  target.style.fontSize = style.fontSize;
  target.style.fontStretch = style.fontStretch;
  target.style.fontStyle = style.fontStyle;
  target.style.fontVariant = style.fontVariant;
  target.style.fontWeight = style.fontWeight;
  target.style.letterSpacing = style.letterSpacing;
  for (const variable of ["--brera-font-override", "--brera-font-force"]) {
    const value = style.getPropertyValue(variable).trim();
    if (value) target.style.setProperty(variable, value);
    else target.style.removeProperty(variable);
  }
}

function appendMeasuredNode(
  node: Node,
  parent: Node,
  images: ReadonlyMap<string, HtmlLayoutImage>,
  fontSize: number,
  defaultFont: HTMLElement,
  focusColor: number | undefined,
): { nobr: boolean; break: boolean } {
  if (node.nodeType === Node.TEXT_NODE) {
    parent.appendChild(document.createTextNode(node.textContent ?? ""));
    return { nobr: false, break: false };
  }
  if (!(node instanceof Element)) return { nobr: false, break: false };
  const name = node.localName;
  if (name === "br") return { nobr: false, break: true };
  if (name === "img") {
    const source = node.getAttribute("src") ?? "";
    const image = images.get(source);
    if (!image) {
      const fallback = document.createElement("span");
      copyComputedFont(defaultFont, fallback);
      parent.appendChild(fallback);
      fallback.textContent = imageAltText(node);
      return { nobr: false, break: false };
    }
    const specifiedHeight = mixedLength(node.getAttribute("height"), fontSize, 0);
    const height = specifiedHeight === 0 ? fontSize : specifiedHeight;
    const specifiedWidth = mixedLength(node.getAttribute("width"), fontSize, 0);
    const width =
      specifiedWidth === 0
        ? (image.width * Math.abs(height)) / image.height
        : specifiedWidth;
    appendMeasuredSpace(parent, Math.abs(width));
    return { nobr: false, break: false };
  }
  if (name === "shape") {
    const values = (node.getAttribute("param") ?? "")
      .split(",")
      .map((value) => mixedLength(value.trim(), fontSize, Number.NaN));
    const type = node.getAttribute("type")?.toLowerCase();
    const width =
      type === "space" && values.length === 1
        ? (values[0] ?? Number.NaN)
        : type === "rect" && values.length === 1 && (values[0] ?? Number.NaN) > 0
          ? (values[0] ?? Number.NaN)
          : type === "rect" && values.length === 4 &&
              (values[0] ?? Number.NaN) >= 0 &&
              (values[2] ?? Number.NaN) > 0 &&
              (values[3] ?? Number.NaN) > 0
            ? (values[0] ?? 0) + (values[2] ?? 0)
            : Number.NaN;
    if (!Number.isFinite(width)) {
      const fallback = document.createElement("span");
      copyComputedFont(defaultFont, fallback);
      fallback.textContent = shapeAltText(node, focusColor);
      parent.appendChild(fallback);
      return { nobr: false, break: false };
    }
    appendMeasuredSpace(parent, width);
    return { nobr: false, break: false };
  }
  const span = document.createElement("span");
  parent.appendChild(span);
  if (name === "b") span.style.fontWeight = "700";
  if (name === "i") span.style.fontStyle = "italic";
  if (name === "font") {
    const face = node.getAttribute("face") ?? node.getAttribute("fontname");
    if (face) span.style.fontFamily = consoleFontFamily(face);
  }
  let nobr = name === "nobr";
  let break_ = false;
  for (const child of node.childNodes) {
    const result = appendMeasuredNode(
      child,
      span,
      images,
      fontSize,
      defaultFont,
      focusColor,
    );
    nobr ||= result.nobr;
    if (result.break) {
      break_ = true;
      break;
    }
  }
  return { nobr, break: break_ };
}

function shapeAltText(node: Element, focusColor = DEFAULT_FOCUS_COLOR): string {
  const type = (node.getAttribute("type") ?? "").toLowerCase();
  const params = (node.getAttribute("param") ?? "")
    .split(",")
    .map((value) => canonicalShapeValue(value.trim()))
    .join(", ");
  let text = `<shape type='${type}' param='${params}'`;
  const color = node.getAttribute("color");
  if (color !== null) text += ` color='${canonicalShapeColor(color)}'`;
  const buttonColor = node.getAttribute("bcolor");
  const canonicalButtonColor = buttonColor === null ? null : canonicalShapeColor(buttonColor);
  if (canonicalButtonColor !== null && parseShapeColor(canonicalButtonColor) !== focusColor) {
    text += ` bcolor='${canonicalButtonColor}'`;
  }
  return `${text}>`;
}

function canonicalShapeValue(value: string): string {
  const match = value.match(/^([+-]?\d+)(px)?$/i);
  if (!match) return value;
  return `${Number(match[1])}${match[2] ? "px" : ""}`;
}

function canonicalShapeColor(value: string): string {
  const match = value.trim().match(/^#(?:0x)?([\da-f]+)$/i);
  if (match) {
    const number = Number.parseInt(match[1] ?? "", 16);
    if (Number.isInteger(number) && number >= 0 && number <= 0xffffff) {
      return `#${number.toString(16).padStart(6, "0").toUpperCase()}`;
    }
  }
  const number = namedShapeColor(value);
  return number === undefined
    ? value
    : `#${number.toString(16).padStart(6, "0").toUpperCase()}`;
}

const SHAPE_COLOR_OVERRIDES: Readonly<Record<string, number>> = {
  activeborder: 0xd4d0c8,
  activecaption: 0x0054e3,
  activecaptiontext: 0xffffff,
  appworkspace: 0x808080,
  control: 0xece9d8,
  controldark: 0xaca899,
  controldarkdark: 0x716f64,
  controllight: 0xf1efe2,
  controllightlight: 0xffffff,
  controltext: 0x000000,
  desktop: 0x004e98,
  graytext: 0xaca899,
  highlight: 0x316ac5,
  highlighttext: 0xffffff,
  hottrack: 0x000080,
  inactiveborder: 0xd4d0c8,
  inactivecaption: 0x7a96df,
  inactivecaptiontext: 0xd8e4f8,
  info: 0xffffe1,
  infotext: 0x000000,
  menu: 0xffffff,
  menutext: 0x000000,
  scrollbar: 0xd4d0c8,
  window: 0xffffff,
  windowframe: 0x000000,
  windowtext: 0x000000,
  buttonface: 0xf0f0f0,
  buttonhighlight: 0xffffff,
  buttonshadow: 0xa0a0a0,
  gradientactivecaption: 0xb9d1ea,
  gradientinactivecaption: 0xd7e4f2,
  menubar: 0xf0f0f0,
  menuhighlight: 0x3399ff,
  darkseagreen: 0x8fbc8b,
};

let shapeColorContext: CanvasRenderingContext2D | null | undefined;

function namedShapeColor(value: string): number | undefined {
  const name = value.trim().toLowerCase();
  const system = Object.hasOwn(SHAPE_COLOR_OVERRIDES, name) ? SHAPE_COLOR_OVERRIDES[name] : undefined;
  if (system !== undefined) return system;
  shapeColorContext ??= document.createElement("canvas").getContext("2d");
  if (!shapeColorContext) return undefined;
  shapeColorContext.fillStyle = "#010203";
  const sentinel = shapeColorContext.fillStyle;
  shapeColorContext.fillStyle = name;
  if (shapeColorContext.fillStyle === sentinel) return undefined;
  const match = shapeColorContext.fillStyle.match(/^#([\da-f]{6})$/i);
  return match ? Number.parseInt(match[1] ?? "", 16) : undefined;
}

function parseShapeColor(value: string): number | undefined {
  const match = value.trim().match(/^#([\da-f]{1,6})$/i);
  if (!match) return undefined;
  const number = Number.parseInt(match[1] ?? "", 16);
  return Number.isInteger(number) ? number : undefined;
}

function imageAltText(node: Element): string {
  let text = `<img src='${node.getAttribute("src") ?? ""}'`;
  const button = node.getAttribute("srcb");
  if (node.hasAttribute("srcb")) text += ` srcb='${button ?? ""}'`;
  const mapping = node.getAttribute("srcm");
  if (node.hasAttribute("srcm")) text += ` srcm='${mapping ?? ""}'`;
  for (const name of ["height", "width", "ypos"]) {
    const value = node.getAttribute(name);
    const mixed = canonicalMixedLength(value);
    if (mixed !== null) text += ` ${name}='${mixed}'`;
  }
  return `${text}>`;
}

function canonicalMixedLength(value: string | null): string | null {
  if (value === null) return null;
  const mixed = parseMixedLength(value);
  if (mixed === null || mixed.number === 0) return null;
  return mixed.pixels ? `${mixed.number}px` : String(mixed.number);
}

function mixedLength(value: string | null, fontSize: number, fallback: number): number {
  if (value === null) return fallback;
  const mixed = parseMixedLength(value);
  if (mixed === null) return Number.NaN;
  return mixed.pixels ? mixed.number : (mixed.number * fontSize) / 100;
}

function appendMeasuredSpace(parent: Node, width: number): void {
  const span = document.createElement("span");
  span.style.display = "inline-block";
  if (width >= 0) {
    span.style.width = `${width}px`;
  } else {
    span.style.width = "0";
    span.style.marginLeft = `${width}px`;
  }
  parent.appendChild(span);
}

function htmlToken(value: string, index: number): string {
  const entity = value
    .slice(index)
    .match(/^&(?:amp|gt|lt|quot|apos|#\d+|#x[0-9a-f]+);/i)?.[0];
  const codePoint = value.codePointAt(index);
  return entity ?? (codePoint === undefined ? "" : String.fromCodePoint(codePoint));
}

function tagEnd(value: string, start: number): number {
  let quote = "";
  let escaped = false;
  for (let index = start; index < value.length; index++) {
    const character = value[index] ?? "";
    if (quote) {
      if (escaped) {
        escaped = false;
        continue;
      }
      if (character === "\\") {
        escaped = true;
        continue;
      }
      if (character === quote) quote = "";
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      continue;
    }
    if (character === ">") return index;
  }
  return -1;
}

function tagName(value: string): string {
  return value.trim().match(/^[^\s/>]+/)?.[0]?.toLowerCase() ?? "";
}
