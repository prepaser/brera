import { compareDirectoryFileOrder } from "./project-scan.js";
import type { ProgramBundle, ProgramSource, ProjectDataFile } from "./protocol.js";
import { RUNTIME_CONFIG_LAYERS, RUNTIME_CONFIG_SETTINGS } from "./runtime-config.generated.js";
import type { ExtensionReport } from "./extension-report.js";
import { spriteKey } from "./sprite-key.js";

export type SourcePatchDirective =
  | {
      type: "patch";
      expected?: number;
      pattern: string;
      replacement: string;
      flags: string;
    }
  | {
      type: "patchWithFilename";
      expected?: number;
      filename: string;
      pattern: string;
      replacement: string;
      flags: string;
    }
  | {
      type: "patchByFilename";
      expected?: number;
      filename: string;
      source: string;
    };

export interface SourceOverlay {
  readonly raw: readonly ProgramSource[];
  readonly memory: readonly ProgramSource[];
  readonly changedPaths: ReadonlySet<string>;
}

const PATCH_DIRECTIVE =
  /^(PATCH|PATCHWITHFILENAME|PATCHBYFILENAME)\s*\(([\s\S]*)\)\s*$/i;
export interface SourcePatchContext {
  readonly debugMode: boolean;
  readonly ignoreCase: boolean;
  readonly allowFullSpace: boolean;
  readonly macros: ReadonlySet<string>;
  readonly renames: ReadonlyMap<string, string>;
  readonly continuationSeparator: string;
  readonly headerPatches?: ReadonlyMap<ProgramSource, { source: string; directives: SourcePatchDirective[] }>;
  readonly collectMacros?: boolean;
  readonly onlyUnconditional?: boolean;
}

type SourcePatchBlock = "conditional" | "skip";

interface SourcePatchConditional {
  readonly parentActive: boolean;
  active: boolean;
  matched: boolean;
  inElse: boolean;
}

export const DEFAULT_PATCH_CONTEXT: SourcePatchContext = {
  debugMode: false,
  ignoreCase: true,
  allowFullSpace: true,
  macros: new Set(),
  renames: new Map(),
  continuationSeparator: " ",
};

function sourcePatchIdentifier(value: string, ignoreCase: boolean): string {
  if (!ignoreCase) return value;
  return Array.from(value, (character) => {
    const point = character.codePointAt(0)!;
    if (point === 0x017f || (point >= 0x16ea0 && point <= 0x16ed3)) return character;
    return spriteKey(character);
  }).join("");
}

function compareCodePoints(left: string, right: string): number {
  let a = 0;
  let b = 0;
  while (a < left.length && b < right.length) {
    const x = left.codePointAt(a)!;
    const y = right.codePointAt(b)!;
    if (x !== y) return x < y ? -1 : 1;
    a += x > 0xffff ? 2 : 1;
    b += y > 0xffff ? 2 : 1;
  }
  return Number(a < left.length) - Number(b < right.length);
}

function sourcePatchTrimStart(value: string, allowFullSpace: boolean): string {
  return value.replace(allowFullSpace
    ? /^[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/
    : /^[ \t]+/, "");
}

function sourcePatchTrim(value: string, allowFullSpace: boolean): string {
  return sourcePatchTrimEnd(sourcePatchTrimStart(value, allowFullSpace));
}

function sourcePatchTrimEnd(value: string): string {
  return value.replace(/[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/, "");
}

function sourcePatchOriginalOffset(raw: string, renames: ReadonlyMap<string, string>, offset: number): number {
  let rawOffset = 0;
  let renamedOffset = 0;
  for (const match of raw.matchAll(/\[\[[^\r\n]*?\]\]/g)) {
    const start = match.index;
    const literal = start - rawOffset;
    if (offset <= renamedOffset + literal) return rawOffset + offset - renamedOffset;
    renamedOffset += literal;
    const end = start + match[0].length;
    const replacement = renames.get(match[0]) ?? match[0];
    if (offset <= renamedOffset + replacement.length) {
      return replacement === match[0] ? start + offset - renamedOffset : end;
    }
    renamedOffset += replacement.length;
    rawOffset = end;
  }
  return rawOffset + offset - renamedOffset;
}

class SourcePatchPreprocessor {
  readonly #context: SourcePatchContext;
  readonly #conditionals: SourcePatchConditional[] = [];
  readonly #blocks: SourcePatchBlock[] = [];
  #skip = false;

  constructor(context: SourcePatchContext) {
    this.#context = context;
  }

  active(): boolean {
    const frame = this.#conditionals.at(-1);
    return !frame || (frame.parentActive && frame.active);
  }

  canContinue(): boolean {
    return this.active() && !this.#skip;
  }

  line(raw: string, renamed: string): { readonly original: string; readonly effective: string } | null {
    const { debugMode, ignoreCase, allowFullSpace, macros, renames } = this.#context;
    const trimmed = sourcePatchTrimStart(renamed, allowFullSpace);
    const prefix = trimmed.slice(0, 3);
    if (prefix === ";#;" && !debugMode) return null;
    const forced = prefix === ";!;" || prefix === ";^;" || prefix === ";#;";
    const effective = forced ? trimmed.slice(3) : renamed;
    const originalOffset = forced ? sourcePatchOriginalOffset(raw, renames, renamed.length - trimmed.length + 3) : 0;
    const original = sourcePatchTrim(stripSourcePatchComment(raw.slice(originalOffset)), allowFullSpace);
    const line = sourcePatchTrim(stripSourcePatchComment(effective), allowFullSpace);
    const control = /^\[(.*)\]$/s.exec(line);
    if (control) {
      const inner = sourcePatchTrim(control[1]!, allowFullSpace);
      const match = (allowFullSpace
        ? /^([^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+)(?:[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+(.*))?$/s
        : /^([^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f]+)(?:[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f]+(.*))?$/s).exec(inner);
      if (match) {
        const name = ignoreCase ? match[1]!.toUpperCase() : match[1]!;
        const arg = sourcePatchTrim(match[2] ?? "", true);
        if (name === "SKIPSTART" && !arg) {
          if (!this.#skip) {
            this.#skip = true;
            this.#blocks.push("skip");
          }
          return null;
        }
        if (name === "SKIPEND" && !arg) {
          if (this.#blocks.at(-1) === "skip") {
            this.#blocks.pop();
            this.#skip = false;
          }
          return null;
        }
        if ((name === "IF" && arg) || ((name === "IF_DEBUG" || name === "IF_NDEBUG") && !arg)) {
          const condition = name === "IF_DEBUG" ? debugMode : name === "IF_NDEBUG" ? !debugMode :
            macros.has(sourcePatchIdentifier(arg, ignoreCase));
          this.#conditionals.push({ parentActive: this.active(), active: condition, matched: condition, inElse: false });
          this.#blocks.push("conditional");
          return null;
        }
        if (name === "ELSEIF" && arg && this.#blocks.at(-1) === "conditional") {
          const frame = this.#conditionals.at(-1)!;
          if (!frame.inElse) {
            const condition = macros.has(sourcePatchIdentifier(arg, ignoreCase));
            frame.active = !frame.matched && condition;
            frame.matched ||= condition;
          }
          return null;
        }
        if (name === "ELSE" && !arg && this.#blocks.at(-1) === "conditional") {
          const frame = this.#conditionals.at(-1)!;
          frame.active = !frame.matched;
          frame.matched = true;
          frame.inElse = true;
          return null;
        }
        if (name === "ENDIF" && !arg && this.#blocks.at(-1) === "conditional") {
          this.#blocks.pop();
          this.#conditionals.pop();
          return null;
        }
      }
    }
    return this.active() && !this.#skip && !(this.#context.onlyUnconditional && this.#conditionals.length)
      ? { original, effective: line }
      : null;
  }
}

function continuationPrefix(raw: string): string | null {
  const line = sourcePatchTrim(stripSourcePatchComment(raw), true);
  if (!line.endsWith("{")) return null;
  const prefix = sourcePatchTrimEnd(line.slice(0, -1));
  let quote = "";
  let escaped = false;
  let depth = 0;
  let noClosingSingleQuote = false;
  const formBudget = { remaining: prefix.length * 16 + 256 };
  for (let index = 0; index < prefix.length; index += 1) {
    const character = prefix[index];
    if (!quote && character === "@" && (prefix[index + 1] === '"' || prefix[index + 1] === "'")) {
      const end = sourcePatchFormEnd(prefix, index, formBudget);
      if (end !== null) {
        index = end - 1;
        continue;
      }
    }
    if (quote) {
      if (escaped) escaped = false;
      else if (character === "\\") escaped = true;
      else if (character === quote) quote = "";
    } else if (character === '"') quote = character;
    else if (character === "'" && !noClosingSingleQuote) {
      if (hasClosingSingleQuote(prefix, index + 1)) quote = character;
      else noClosingSingleQuote = true;
    }
    else if (character === "{") depth += 1;
    else if (character === "}") depth = Math.max(0, depth - 1);
  }
  return depth ? null : prefix;
}

function independentSourcePatchPart(text: string): boolean {
  let quote = "";
  let escaped = false;
  const formBudget = { remaining: text.length * 16 + 256 };
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index];
    if (quote) {
      if (escaped) escaped = false;
      else if (character === "\\") escaped = true;
      else if (character === quote) quote = "";
    } else if (character === "@" && (text[index + 1] === '"' || text[index + 1] === "'")) {
      const end = sourcePatchFormEnd(text, index, formBudget);
      if (end === null) return false;
      index = end - 1;
    } else if (character === "'") {
      if (!hasClosingSingleQuote(text, index + 1)) return false;
      quote = character;
    } else if (character === '"') {
      quote = character;
    } else if (character === ";") {
      return false;
    }
  }
  return !quote;
}

function joinSimpleSourcePatchParts(
  prefix: string,
  parts: readonly string[],
  separator: string,
  bare: boolean,
): string {
  const fragments = [prefix];
  let hasPart = false;
  let quote = false;
  let escaped = false;
  const scan = (text: string, stopAtComment: boolean): number => {
    for (let index = 0; index < text.length; index += 1) {
      const character = text[index];
      if (quote) {
        if (escaped) escaped = false;
        else if (character === "\\") escaped = true;
        else if (character === '"') quote = false;
      } else if (character === '"') quote = true;
      else if (character === ";" && stopAtComment) return index;
    }
    return text.length;
  };
  scan(prefix, false);
  for (const part of parts) {
    const piece = bare ? part : sourcePatchTrim(part, true);
    const candidate = (hasPart || prefix ? separator : "") + piece;
    const priorQuote: boolean = quote;
    const priorEscaped: boolean = escaped;
    const end = scan(candidate, true);
    const clean = candidate.slice(0, end);
    quote = priorQuote;
    escaped = priorEscaped;
    scan(clean, false);
    fragments.push(clean);
    hasPart = true;
  }
  return fragments.join("");
}

function joinBenignSourcePatchParts(
  prefix: string,
  parts: readonly string[],
  separator: string,
  bare: boolean,
): string | null {
  if (!prefix || /[;'"@\\%{}\[\]]/.test(separator)) return null;
  if (prefix.includes("@") && parts.some((part) => part.includes("%"))) {
    const form = Math.max(prefix.indexOf('@"'), prefix.indexOf("@'"));
    const before = prefix.slice(0, form);
    const body = prefix.slice(form + 2);
    if (form < 0 || /["'@\\{}%]/.test(before) || /["'@\\{}]/.test(body) ||
      (body.match(/%/g)?.length ?? 0) % 2 !== 0) return null;
  }
  const probe = prefix + separator + "A;";
  const result = stripSourcePatchComment(probe);
  const retainsSemicolons = result === probe;
  if (!retainsSemicolons && result !== probe.slice(0, -1)) return null;
  if (!retainsSemicolons && parts.some((part) => /^;[!^#];/.test(sourcePatchTrimStart(part, true)))) return null;
  const fragments = [prefix];
  for (const part of parts) {
    const clean = stripSourcePatchComment(part, false);
    if (!retainsSemicolons && sourcePatchTrimStart(part, true).startsWith(";") && !sourcePatchTrim(clean, true)) continue;
    const value = retainsSemicolons ? part : clean;
    fragments.push(separator, bare ? value : sourcePatchTrim(value, true));
  }
  return fragments.join("");
}

function* sourcePatchLines(
  lines: readonly string[],
  context: SourcePatchContext,
): Generator<{ start: number; end: number; line: ReturnType<SourcePatchPreprocessor["line"]> }> {
  const preprocessor = new SourcePatchPreprocessor(context);
  const renamedLines = lines.map((line) => line.includes("[[")
    ? line.replace(/\[\[[^\r\n]*?\]\]/g, (token) => context.renames.get(token) ?? token)
    : line);
  const closings: (number | undefined)[] = new Array(lines.length);
  let closing: number | undefined;
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    closings[index] = closing;
    if (sourcePatchTrim(stripSourcePatchComment(renamedLines[index] ?? ""), true) === "}") closing = index;
  }
  for (let start = 0; start < lines.length; start += 1) {
    let end = start;
    let raw = lines[start] ?? "";
    let renamed = renamedLines[start] ?? "";
    const prefix = preprocessor.canContinue() ? continuationPrefix(renamed) : null;
    const closing = closings[start];
    if (prefix !== null && closing !== undefined) {
      const parts = renamedLines.slice(start + 1, closing);
      if (!parts.some((part) => sourcePatchTrimStart(part, true) === "{")) {
        const bare = prefix === "";
        const separator = bare ? context.continuationSeparator : " ";
        let joined = prefix;
        let original = continuationPrefix(raw) ?? prefix;
        let hasPart = false;
        const simpleParts = [joined, original, ...parts, ...lines.slice(start + 1, closing)];
        const hasForm = simpleParts.some((part) => part.includes("@"));
        const quotedComments = simpleParts.some((part) => part.includes('"')) &&
          parts.some((part) => sourcePatchTrimStart(part, true).startsWith(";"));
        const simple = !/[;'"@\\]/.test(separator) &&
          !quotedComments && simpleParts.every((part) => !/'/.test(part) && (!hasForm || !/[%{\\]/.test(part)));
        const sameParts = joined === original && parts.every((part, index) => part === lines[start + 1 + index]);
        const noComments = !simple && sameParts && !joined.includes(";") && !separator.includes(";") &&
          parts.every((part) => !part.includes(";"));
        const independentParts = !simple && !noComments && Boolean(separator) && !/[;'\"@]/.test(separator) &&
          independentSourcePatchPart(joined) && independentSourcePatchPart(original) &&
          parts.every((part, index) => [part, lines[start + 1 + index] ?? ""].every((value) => {
            const trimmed = sourcePatchTrimStart(value, true);
            const marker = trimmed.slice(0, 3);
            const effective = marker === ";!;" || marker === ";^;" || marker === ";#;" ? trimmed.slice(3) : value;
            return independentSourcePatchPart(stripSourcePatchComment(effective));
          }));
        if (simple) {
          const effectiveParts: string[] = [];
          const originalParts: string[] = [];
          for (const [offset, part] of parts.entries()) {
            const trimmed = sourcePatchTrimStart(part, true);
            const marker = trimmed.slice(0, 3);
            if (marker === ";#;" && !context.debugMode) continue;
            const effective = marker === ";!;" || marker === ";^;" || marker === ";#;" ? trimmed.slice(3) : part;
            if (sourcePatchTrimStart(effective, true).startsWith(";") && !sourcePatchTrim(stripSourcePatchComment(effective), true)) continue;
            hasPart = true;
            effectiveParts.push(effective);
            const rawPart = lines[start + 1 + offset] ?? "";
            const rawTrimmed = sourcePatchTrimStart(rawPart, true);
            const rawMarker = rawTrimmed.slice(0, 3);
            originalParts.push(rawMarker === ";!;" || rawMarker === ";^;" || rawMarker === ";#;"
              ? rawTrimmed.slice(3) : rawPart);
          }
          joined = joinSimpleSourcePatchParts(joined, effectiveParts, separator, bare);
          original = sameParts ? joined : joinSimpleSourcePatchParts(original, originalParts, separator, bare);
        } else if (noComments || independentParts) {
          const fragments: string[] = [];
          const originalFragments: string[] = [];
          for (const [offset, part] of parts.entries()) {
            const trimmed = sourcePatchTrimStart(part, true);
            const marker = trimmed.slice(0, 3);
            if (marker === ";#;" && !context.debugMode) continue;
            const effective = marker === ";!;" || marker === ";^;" || marker === ";#;" ? trimmed.slice(3) : part;
            const clean = stripSourcePatchComment(effective, false);
            if (sourcePatchTrimStart(effective, true).startsWith(";") && !sourcePatchTrim(clean, true)) continue;
            hasPart = true;
            fragments.push(bare ? clean : sourcePatchTrim(clean, true));
            const rawPart = lines[start + 1 + offset] ?? "";
            const rawTrimmed = sourcePatchTrimStart(rawPart, true);
            const rawMarker = rawTrimmed.slice(0, 3);
            const rawEffective = rawMarker === ";!;" || rawMarker === ";^;" || rawMarker === ";#;"
              ? rawTrimmed.slice(3) : rawPart;
            const rawClean = stripSourcePatchComment(rawEffective, false);
            originalFragments.push(bare ? rawClean : sourcePatchTrim(rawClean, true));
          }
          joined = (joined ? [joined, ...fragments] : fragments).join(separator);
          original = sameParts ? joined : (original ? [original, ...originalFragments] : originalFragments).join(separator);
        } else {
          for (let offset = 0; offset < parts.length; offset += 1) {
            const part = parts[offset]!;
            const benign = (value: string) => /^(?:[\p{L}\p{N}_ \t;=#!^]|%[\p{L}\p{N}_ \t;=#!^]*%)*$/u.test(value);
            if (benign(part) && benign(lines[start + 1 + offset] ?? "")) {
              let end = offset + 1;
              while (end < parts.length && benign(parts[end]!) && benign(lines[start + 1 + end] ?? "")) end += 1;
              if (end - offset > 1) {
                const run = parts.slice(offset, end);
                const rawRun = lines.slice(start + 1 + offset, start + 1 + end);
                const next = joinBenignSourcePatchParts(joined, run, separator, bare);
                const nextOriginal = joinBenignSourcePatchParts(original, rawRun, separator, bare);
                if (next !== null && nextOriginal !== null) {
                  hasPart ||= run.some((value) => !sourcePatchTrimStart(value, true).startsWith(";") || Boolean(sourcePatchTrim(stripSourcePatchComment(value), true)));
                  joined = next;
                  original = nextOriginal;
                  offset = end - 1;
                  continue;
                }
              }
            }
            const trimmed = sourcePatchTrimStart(part, true);
            const marker = trimmed.slice(0, 3);
            const isMarker = marker === ";!;" || marker === ";^;" || marker === ";#;";
            const markerPrefix = `${joined} A${part.slice(0, part.length - trimmed.length)}`;
            const activeMarker = isMarker && stripSourcePatchComment(markerPrefix + trimmed) === sourcePatchTrimEnd(markerPrefix);
            if (activeMarker && marker === ";#;" && !context.debugMode) continue;
            const effective = activeMarker ? trimmed.slice(3) : part;
            const delimiter = hasPart || joined ? separator : "";
            const piece = bare ? effective : sourcePatchTrim(effective, true);
            const next = stripSourcePatchComment(joined + delimiter + piece, false);
            const effectiveTrimmed = sourcePatchTrimStart(effective, true);
            if (effectiveTrimmed.startsWith(";") &&
              next.length <= joined.length + delimiter.length + effective.length - effectiveTrimmed.length) continue;
            joined = next;
            const rawPart = lines[start + 1 + offset] ?? "";
            const rawTrimmed = sourcePatchTrimStart(rawPart, true);
            const rawMarker = rawTrimmed.slice(0, 3);
            const originalPart = activeMarker && (rawMarker === ";!;" || rawMarker === ";^;" || rawMarker === ";#;")
              ? rawTrimmed.slice(3) : rawPart;
            if (hasPart || original) original += separator;
            original += bare ? originalPart : sourcePatchTrim(originalPart, true);
            original = stripSourcePatchComment(original, false);
            hasPart = true;
          }
        }
        if (bare && hasPart) {
          joined += separator;
          original += separator;
        } else if (!bare) {
          if (joined.endsWith(",")) joined = joined.slice(0, -1);
          if (original.endsWith(",")) original = original.slice(0, -1);
        }
        raw = original;
        renamed = joined;
        end = closing;
      }
    }
    yield { start, end, line: preprocessor.line(raw, renamed) };
    start = end;
  }
}

export function parseSourcePatchDirectives(source: string): SourcePatchDirective[] {
  return extractSourcePatchDirectives(source).directives;
}

export function extractSourcePatchDirectives(source: string, context: SourcePatchContext = DEFAULT_PATCH_CONTEXT): {
  source: string;
  directives: SourcePatchDirective[];
} {
  const directives: SourcePatchDirective[] = [];
  const lines = source.split(/\r\n|\r|\n/);
  const lineEndings = source.match(/\r\n|\r|\n/g) ?? [];
  let topLevel = true;
  for (const { start, end, line } of sourcePatchLines(lines, context)) {
    if (line === null) continue;
    if (context.collectMacros && context.macros instanceof Set) {
      addSourcePatchMacro(line.effective, context, context.macros);
    }
    if (line.effective.startsWith("@")) {
      if (!context.collectMacros) break;
      topLevel = false;
    }
    if (!topLevel) continue;
    const match = PATCH_DIRECTIVE.exec(line.original);
    if (!match?.[1] || match[2] === undefined) continue;
    if (start !== end && !lines.slice(start + 1, end).some((raw) => {
      const trimmed = sourcePatchTrimStart(raw, context.allowFullSpace);
      const prefix = trimmed.slice(0, 3);
      const effective = prefix === ";!;" || prefix === ";^;" || prefix === ";#;" ? trimmed.slice(3) : raw;
      return PATCH_DIRECTIVE.test(sourcePatchTrim(stripSourcePatchComment(effective), context.allowFullSpace));
    })) continue;
    const name = match[1].toUpperCase();
    const args = splitArguments(match[2]).map(decodeArgument);
    if (name === "PATCH" && args[0] !== undefined && args[1] !== undefined) {
      directives.push({
        type: "patch",
        pattern: args[0],
        replacement: args[1],
        flags: normalizeFlags(args[2]),
        ...expectedPatchMatches(args[3]),
      });
    } else if (
      name === "PATCHWITHFILENAME" &&
      args[0] !== undefined &&
      args[1] !== undefined &&
      args[2] !== undefined
    ) {
      directives.push({
        type: "patchWithFilename",
        filename: args[0],
        pattern: args[1],
        replacement: args[2],
        flags: normalizeFlags(args[3]),
        ...expectedPatchMatches(args[4]),
      });
    } else if (
      name === "PATCHBYFILENAME" &&
      args[0] !== undefined &&
      args[1] !== undefined
    ) {
      directives.push({
        type: "patchByFilename",
        filename: args[0],
        source: args[1],
        ...expectedPatchMatches(args[2]),
      });
    } else {
      throw new Error(`invalid ${name} declaration`);
    }
    for (let index = start; index <= end; index += 1) lines[index] = "";
  }
  return {
    source: lines.map((line, index) => line + (lineEndings[index] ?? "")).join(""),
    directives,
  };
}

function expectedPatchMatches(value: string | undefined): { expected?: number } {
  if (value === undefined) return {};
  if (!/^(?:0|[1-9][0-9]*)$/u.test(value)) throw new Error("patch expected count must be a non-negative integer");
  const expected = Number(value);
  if (!Number.isSafeInteger(expected)) throw new Error("patch expected count is too large");
  return { expected };
}

function addSourcePatchMacro(line: string, context: SourcePatchContext, macros: Set<string>): void {
  if (!line.startsWith("#")) return;
  const inner = sourcePatchTrimStart(line.slice(1), context.allowFullSpace);
  const match = (context.allowFullSpace
    ? /^([^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+)[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+([^\s\u0085]+)/
    : /^([^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f]+)[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f]+([^\s\u0085]+)/).exec(inner);
  if (!match || (context.ignoreCase ? match[1]!.toUpperCase() : match[1]) !== "DEFINE") return;
  const name = match[2]!;
  if (!/^[_a-zA-Z\u0080-\u{10FFFF}][_a-zA-Z0-9\u0080-\u{10FFFF}]*$/u.test(name)) return;
  macros.add(sourcePatchIdentifier(name, context.ignoreCase));
}

export function sourcePatchContext(
  sources: readonly { readonly source: ProgramSource; readonly layer: number }[],
  dataFiles: readonly ProjectDataFile[],
  debugMode: boolean,
  explicitRenames: ProgramBundle["renames"],
  explicitConfig: ProgramBundle["projectConfig"],
  extensionSources: ReadonlySet<ProgramSource>,
  needsMacros: boolean,
): SourcePatchContext {
  const values = new Map<string, boolean>();
  const specs = RUNTIME_CONFIG_SETTINGS.filter((spec) =>
    spec.code === "IgnoreCase" || spec.code === "SystemAllowFullSpace" ||
    spec.code === "UseRenameFile" || spec.code === "UseReplaceFile" || spec.code === "SortWithFilename" ||
    spec.code === "ReplaceContinuationBR");
  let continuationSeparator = " ";
  for (const spec of specs) values.set(spec.code, spec.default === 1);
  for (const layer of RUNTIME_CONFIG_LAYERS) {
    if (layer.parser !== "config") continue;
    const files = dataFiles.filter(({ path }) => {
      const normalized = path.replaceAll("\\", "/").toLowerCase();
      return normalized === layer.path.toLowerCase() || normalized === layer.fallbackPath?.toLowerCase();
    });
    for (const priority of [...new Set(files.map(({ layer: value }) => value ?? 0))].sort((a, b) => a - b)) {
      const group = files.filter(({ layer: value }) => (value ?? 0) === priority);
      const find = (path: string) => group.find((file) => file.path.replaceAll("\\", "/") === path) ??
        group.find((file) => file.path.replaceAll("\\", "/").toLowerCase() === path.toLowerCase());
      const file = find(layer.path) ?? (layer.fallbackPath ? find(layer.fallbackPath) : undefined);
      if (!file) continue;
      for (const raw of file.text.replace(/\r\n?/g, "\n").split("\n")) {
        const line = sourcePatchTrim(raw.replace(/^\uFEFF+/, ""), true);
        if (!line || line.startsWith(";")) continue;
        const separator = line.indexOf(":");
        if (separator < 0) continue;
        const key = sourcePatchTrim(line.slice(0, separator), true).replace(/[a-z]/g, (character) => character.toUpperCase());
        const spec = specs.find((candidate) =>
          [candidate.code, candidate.japanese, candidate.english].some((name) =>
            name.replace(/[a-z]/g, (character) => character.toUpperCase()) === key));
        if (!spec) continue;
        const value = sourcePatchTrim(line.slice(separator + 1), true);
        if (spec.code === "ReplaceContinuationBR") {
          continuationSeparator = value.replaceAll('"', "");
          continue;
        }
        const upper = value.replace(/[a-z]/g, (character) => character.toUpperCase());
        if (upper === "YES" || upper === "TRUE" || value === "前") values.set(spec.code, true);
        else if (upper === "NO" || upper === "FALSE" || value === "後") values.set(spec.code, false);
        else if (/^[+-]?\d+$/.test(value)) {
          const number = Number(value);
          if (Number.isSafeInteger(number) && number >= -2147483648 && number <= 2147483647) {
            values.set(spec.code, number !== 0);
          }
        }
      }
    }
  }
  if (explicitConfig) {
    for (const spec of specs) values.set(spec.code, spec.default === 1);
    values.set("UseRenameFile", explicitConfig.useRename ?? false);
    values.set("UseReplaceFile", explicitConfig.useReplace ?? true);
    const runtimeValues = (explicitConfig as typeof explicitConfig & {
      runtimeValues?: Record<string, { type: string; value: unknown }>;
    }).runtimeValues;
    const configuredSeparator = runtimeValues?.ReplaceContinuationBR;
    continuationSeparator = configuredSeparator?.type === "string" && typeof configuredSeparator.value === "string"
      ? configuredSeparator.value.replaceAll('"', "") : " ";
    for (const code of ["IgnoreCase", "SystemAllowFullSpace", "SortWithFilename"]) {
      const value = runtimeValues?.[code];
      if (value?.type === "int" && (typeof value.value === "number" || typeof value.value === "bigint")) {
        values.set(code, value.value !== 0 && value.value !== 0n);
      }
    }
  }
  const ignoreCase = values.get("IgnoreCase") ?? true;
  const allowFullSpace = values.get("SystemAllowFullSpace") ?? true;
  const renames = new Map<string, string>();
  if (values.get("UseRenameFile")) {
    for (const file of runtimeDataFiles(dataFiles)) {
      if (file.path.replaceAll("\\", "/").split("/").at(-1)?.toLowerCase() !== "_rename.csv") continue;
      for (const raw of file.text.replace(/\r\n?/g, "\n").split("\n")) {
        const line = sourcePatchTrim(raw.replace(/^\uFEFF+/, ""), true);
        if (!line || line.startsWith(";")) continue;
        const separators = [...line.matchAll(/(?<!\\),/g)];
        if (separators.length !== 1) continue;
        const separator = separators[0]!.index!;
        renames.set(
          `[[${sourcePatchTrim(line.slice(separator + 1), true)}]]`,
          sourcePatchTrim(line.slice(0, separator), true),
        );
      }
    }
  }
  for (const { key, value } of explicitRenames ?? []) renames.set(key, value);
  const macros = new Set<string>();
  const context: SourcePatchContext = {
    debugMode,
    ignoreCase,
    allowFullSpace,
    macros,
    renames,
    continuationSeparator,
  };
  if (!needsMacros) return context;
  const headerPatches = new Map<ProgramSource, { source: string; directives: SourcePatchDirective[] }>();
  const headers = sources.filter(({ source }) => /\.erh$/i.test(source.path));
  headers.sort((left, right) => left.layer - right.layer ||
    (values.get("SortWithFilename") ? compareDirectoryFileOrder(left.source.path, right.source.path, compareCodePoints) : 0));
  for (const { source } of headers) {
    if (extensionSources.has(source)) {
      headerPatches.set(source, extractSourcePatchDirectives(source.text, { ...context, collectMacros: true }));
      continue;
    }
    for (const { line } of sourcePatchLines(source.text.replace(/\r\n?/g, "\n").split("\n"), context)) {
      if (line !== null) addSourcePatchMacro(line.effective, context, macros);
    }
  }
  return { ...context, headerPatches };
}

function stripSourcePatchComment(raw: string, trimEnd = true): string {
  let quote: '"' | "'" | null = null;
  let escaped = false;
  const formBudget = { remaining: raw.length * 16 + 256 };
  for (let index = 0; index < raw.length; index += 1) {
    const char = raw[index];
    if (quote === null && char === "@" && (raw[index + 1] === '"' || raw[index + 1] === "'")) {
      const end = sourcePatchFormEnd(raw, index, formBudget);
      if (end !== null) {
        index = end - 1;
        continue;
      }
    }
    if (quote !== null) {
      if (escaped) escaped = false;
      else if (char === "\\") escaped = true;
      else if (char === quote) quote = null;
      continue;
    }
    if (char === '"') {
      quote = char;
      continue;
    }
    if (char === "'" && hasClosingSingleQuote(raw, index + 1)) {
      quote = char;
      continue;
    }
    if (char === ";") return trimEnd ? sourcePatchTrimEnd(raw.slice(0, index)) : raw.slice(0, index);
  }
  return trimEnd ? sourcePatchTrimEnd(raw) : raw;
}

function sourcePatchFormEnd(text: string, start: number, budget: { remaining: number }): number | null {
  if (budget.remaining <= 0) return null;
  type Frame = { kind: "string" | "expression" | "ternary"; close: string; depth: number; quote: string; escaped: boolean; branch?: boolean };
  const frames: Frame[] = [{ kind: "string", close: text[start + 1]!, depth: 0, quote: "", escaped: false }];
  for (let index = start + 2; index < text.length; index += 1) {
    if (--budget.remaining < 0) return null;
    const frame = frames.at(-1)!;
    const char = text[index]!;
    if (frame.kind === "string") {
      if (char === frame.close) {
        frames.pop();
        if (frames.length === 0) return index + 1;
      } else if (char === "\\") {
        if (text[index + 1] === "@") {
          frames.push({ kind: "ternary", close: "", depth: 0, quote: "", escaped: false, branch: false });
        }
        index += 1;
      } else if (char === "%" || char === "{") {
        frames.push({ kind: "expression", close: char === "%" ? "%" : "}", depth: 0, quote: "", escaped: false });
      }
      continue;
    }
    if (frame.kind === "ternary" && frame.branch) {
      if (char === "\\") {
        if (text[index + 1] === "@") {
          const question = sourcePatchNestedCondition(text, index + 2, budget);
          const next = question < 0 ? -1 : text.indexOf("\\@", question + 1);
          const after = next < 0 ? -1 : text.indexOf("\\@", next + 2);
          const nested = after >= 0;
          if (question >= 0) budget.remaining -= (next < 0 ? text.length : next) - question;
          if (next >= 0) budget.remaining -= (after < 0 ? text.length : after) - next;
          if (budget.remaining < 0) return null;
          if (nested) frames.push({ kind: "ternary", close: "", depth: 0, quote: "", escaped: false, branch: false });
          else frames.pop();
        }
        index += 1;
      } else if (char === "%" || char === "{") {
        frames.push({ kind: "expression", close: char === "%" ? "%" : "}", depth: 0, quote: "", escaped: false });
      }
      continue;
    }
    if (frame.quote) {
      if (frame.escaped) frame.escaped = false;
      else if (char === "\\") frame.escaped = true;
      else if (char === frame.quote) frame.quote = "";
    } else if (char === "\\" && text[index + 1] === "@") {
      frames.push({ kind: "ternary", close: "", depth: 0, quote: "", escaped: false, branch: false });
      index += 1;
    }
    else if (char === "@" && (text[index + 1] === '"' || text[index + 1] === "'")) {
      frames.push({ kind: "string", close: text[index + 1]!, depth: 0, quote: "", escaped: false });
      index += 1;
    } else if (frame.kind === "ternary" && char === "?" && frame.depth === 0) frame.branch = true;
    else if (char === frame.close && frame.depth === 0) frames.pop();
    else if (char === '"' || char === "'") frame.quote = char;
    else if (char === "(" || char === "[") frame.depth += 1;
    else if (char === ")" || char === "]") frame.depth = Math.max(0, frame.depth - 1);
  }
  return null;
}

function sourcePatchNestedCondition(text: string, start: number, budget: { remaining: number }): number {
  let quote = "";
  let escaped = false;
  let depth = 0;
  for (let index = start; index < text.length; index += 1) {
    if (--budget.remaining < 0) return -1;
    const char = text[index]!;
    if (quote) {
      if (escaped) escaped = false;
      else if (char === "\\") escaped = true;
      else if (char === quote) quote = "";
    } else if (char === '"' || char === "'") quote = char;
    else if (depth === 0 && char === "\\" && text[index + 1] === "@") return -1;
    else if (char === "(" || char === "[") depth += 1;
    else if (char === ")" || char === "]") {
      if (!depth) return -1;
      depth -= 1;
    } else if (depth === 0 && (char === "#" || char === "\r" || char === "\n")) return -1;
    else if (depth === 0 && char === "?") {
      const words = text.slice(start, index).trim().split(/\s+/u);
      return words[0] && (words.length === 1 || words.some((word) => !/^[\p{L}\p{N}_]+$/u.test(word))) ? index : -1;
    }
  }
  return -1;
}

function hasClosingSingleQuote(text: string, start: number): boolean {
  let escaped = false;
  for (let index = start; index < text.length; index += 1) {
    const char = text[index];
    if (escaped) escaped = false;
    else if (char === "\\") escaped = true;
    else if (char === "'") return true;
  }
  return false;
}

export class ExtensionPatchError extends Error {}

export interface OwnedSourcePatch {
  readonly directive: SourcePatchDirective;
  readonly id: string;
}

export function applySourcePatches(
  sources: readonly ProgramSource[],
  directives: readonly SourcePatchDirective[],
): SourceOverlay {
  return applyOwnedSourcePatches(sources, directives.map(directive => ({ id: "", directive })), { patches: [], warnings: [] });
}

export function applyOwnedSourcePatches(
  sources: readonly ProgramSource[],
  directives: readonly OwnedSourcePatch[],
  report?: ExtensionReport,
): SourceOverlay {
  const raw = sources.map(cloneSource);
  const memory = sources.map(cloneSource);
  const changedPaths = new Set<string>();
  const owners = new Map<number, string>();
  for (const { directive, id } of directives) {
    const filePattern = directive.type === "patch" ? null : compileRegex(directive.filename, "i", "filename");
    const regex = directive.type === "patchByFilename" ? null : compileRegex(directive.pattern, directive.flags, "source");
    const counter = report && regex ? new RegExp(regex.source, regex.global ? regex.flags : regex.flags + "g") : null;
    const paths: string[] = [];
    let matches = 0;
    for (const [index, source] of memory.entries()) {
      if (directive.type === "patch" && !isErbSource(source.path)) continue;
      if (filePattern && !pathMatches(source.path, filePattern)) continue;
      const before = source.text;
      let count = 0;
      if (directive.type === "patchByFilename") {
        count = 1;
        source.text = directive.source;
      } else {
        if (counter) {
          for (const _match of before.matchAll(counter)) {
            count++;
            if (!regex!.global) break;
          }
          if (!count) continue;
        }
        regex!.lastIndex = 0;
        source.text = before.replace(regex!, directive.replacement);
      }
      if (!report) {
        if (source.text !== before) changedPaths.add(source.path);
        continue;
      }
      paths.push(source.path);
      matches += count;
      if (source.text !== before) {
        changedPaths.add(source.path);
        const previous = owners.get(index);
        if (previous && previous !== id) {
          const message = `Source ${source.path} was modified by both ${previous} and ${id}.`;
          const overlaps = report.overlaps ??= [];
          if (!overlaps.includes(message)) overlaps.push(message);
        }
        owners.set(index, id);
      }
    }
    if (report) {
      report.patches.push({
        id,
        type: directive.type,
        pattern: directive.type === "patchByFilename" ? "" : directive.pattern,
        ...(directive.type !== "patch" ? { filename: directive.filename } : {}),
        matches,
        paths,
        ...(directive.expected === undefined ? {} : { expected: directive.expected }),
      });
      if (directive.expected !== undefined && matches !== directive.expected) {
        const target = directive.type === "patch" ? directive.pattern : directive.filename;
        throw new ExtensionPatchError(`Extension ${id}: expected ${directive.expected} patch matches, found ${matches} (${target})`);
      }
      if (!matches && directive.expected === undefined) report.warnings.push(`Extension ${id}: patch matched no source${directive.type !== "patch" ? ` (${directive.filename})` : ""}.`);
    }
  }
  return { raw, memory, changedPaths };
}

export function validateSourcePatchDirectives(directives: readonly SourcePatchDirective[]): void {
  for (const directive of directives) {
    if (directive.type !== "patch") compileRegex(directive.filename, "i", "filename");
    if (directive.type !== "patchByFilename") {
      compileRegex(directive.pattern, directive.flags, "source");
    }
  }
}

export function runtimeDataFiles(files: readonly ProjectDataFile[]): readonly ProjectDataFile[] {
  return files
    .map((file, index) => ({
      file,
      index,
      layer: file.layer ?? 0,
      key: file.path.toLowerCase(),
    }))
    .sort((left, right) =>
      left.layer - right.layer || compareUtf8(left.key, right.key) || left.index - right.index,
    )
    .map(({ file }) => file);
}

export function compareUtf8(left: string, right: string): number {
  const leftBytes = new TextEncoder().encode(left);
  const rightBytes = new TextEncoder().encode(right);
  for (let index = 0; index < Math.min(leftBytes.length, rightBytes.length); index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  const difference = leftBytes.length - rightBytes.length;
  return difference || compareUtf16(left, right);
}

function compareUtf16(left: string, right: string): number {
  for (let index = 0; index < Math.min(left.length, right.length); index += 1) {
    const difference = left.charCodeAt(index) - right.charCodeAt(index);
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

function isErbSource(path: string): boolean {
  return path.toLowerCase().endsWith(".erb");
}

export function cloneSource(source: ProgramSource): ProgramSource {
  return { path: source.path, text: source.text, layer: source.layer };
}

function pathMatches(path: string, pattern: RegExp): boolean {
  const name = path.split("/").at(-1) ?? path;
  pattern.lastIndex = 0;
  if (pattern.test(path)) return true;
  pattern.lastIndex = 0;
  return pattern.test(name);
}

function compileRegex(pattern: string, flags: string, label: string): RegExp {
  try {
    return new RegExp(pattern, flags);
  } catch (error) {
    throw new Error(
      `invalid ${label} regular expression: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
}

function normalizeFlags(flags: string | undefined): string {
  const value = flags === undefined ? "g" : flags;
  const allowed = new Set("dgimsuvy");
  for (const flag of value) {
    if (!allowed.has(flag)) throw new Error(`unsupported regular expression flag ${flag}`);
  }
  const unique = [...new Set(value)];
  return unique.join("");
}

function decodeArgument(value: string): string {
  const text = value.trim();
  const quote = text[0];
  const body =
    (quote === '"' || quote === "'") && text.at(-1) === quote ? text.slice(1, -1) : text;
  let result = "";
  for (let index = 0; index < body.length; index += 1) {
    const char = body[index];
    if (char !== "\\" || index + 1 >= body.length) {
      result += char;
      continue;
    }
    const next = body[++index];
    if (next === "n") result += "\n";
    else if (next === "r") result += "\r";
    else if (next === "t") result += "\t";
    else if (next === '"' || next === "'" || next === "\\") result += next;
    else result += `\\${next}`;
  }
  return result;
}

function splitArguments(text: string): string[] {
  const output: string[] = [];
  let start = 0;
  let quote: string | null = null;
  let escaped = false;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (escaped) escaped = false;
      else if (char === "\\") escaped = true;
      else if (char === quote) quote = null;
      continue;
    }
    if (char === '"' || char === "'") quote = char;
    else if (char === ",") {
      output.push(text.slice(start, index).trim());
      start = index + 1;
    }
  }
  if (quote) throw new Error("unterminated string in source patch declaration");
  output.push(text.slice(start).trim());
  return output;
}
