export interface AutomaticChoicePart {
  text: string;
  input?: bigint;
}

type Token =
  | { kind: "space" | "text"; text: string }
  | { kind: "button"; text: string; input: bigint };

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const NUMERIC_CORE = /^(0[xXbB])?[+-]?[0-9]+([eEpP][0-9]+)?$/u;

export function splitAutomaticChoices(text: string): AutomaticChoicePart[] {
  const tokens = tokenize(text);
  if (tokens === null) return [{ text }];
  const buttons = tokens.filter((token) => token.kind === "button");
  if (!buttons.length) return [{ text }];
  if (buttons.length === 1) {
    const input = buttons[0]?.input;
    return [{ text, ...(input === undefined ? {} : { input }) }];
  }

  const first = tokens.findIndex((token) => token.kind === "button");
  const last = tokens.findLastIndex((token) => token.kind === "button");
  const before = tokens.slice(0, first).some((token) => token.kind === "text");
  const after = tokens.slice(last + 1).some((token) => token.kind === "text");
  const alignRight = !before && after;
  const alignLeft = before && !after;
  const flexible = !alignRight && !alignLeft;
  const result: AutomaticChoicePart[] = [];
  let buffer = "";
  let input: bigint | undefined;
  let state = 0;
  const reduce = (): void => {
    if (!buffer) return;
    result.push({ text: buffer, ...(input === undefined ? {} : { input }) });
    buffer = "";
    input = undefined;
  };
  for (const token of tokens) {
    if (token.kind === "space") {
      if (state === 3 && flexible && [...token.text].length >= 2) {
        reduce();
        state = 0;
      }
      buffer += token.text;
    } else if (token.kind === "button") {
      if ((state & 1) !== 0 || alignRight) {
        reduce();
        buffer = token.text;
        input = token.input;
        state = 1;
      } else if (alignLeft) {
        buffer += token.text;
        input = token.input;
        reduce();
        state = 0;
      } else {
        buffer += token.text;
        input = token.input;
        state = 1;
      }
    } else {
      buffer += token.text;
      state |= 2;
    }
  }
  reduce();
  return result;
}

function tokenize(text: string): Token[] | null {
  const result: Token[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    const character = text[cursor] ?? "";
    if (isWhitespace(character)) {
      let end = cursor + character.length;
      while (end < text.length && isWhitespace(text[end] ?? "")) end++;
      result.push({ kind: "space", text: text.slice(cursor, end) });
      cursor = end;
      continue;
    }
    if (character === "]") return null;
    if (character === "[") {
      const end = text.indexOf("]", cursor + 1);
      if (end < 0 || text.slice(cursor + 1, end).includes("[")) return null;
      const core = text.slice(cursor + 1, end);
      const input = parseInput(core);
      result.push(
        input === undefined
          ? { kind: "text", text: text.slice(cursor, end + 1) }
          : { kind: "button", text: text.slice(cursor, end + 1), input },
      );
      cursor = end + 1;
      continue;
    }
    let end = cursor + character.length;
    while (
      end < text.length &&
      !isWhitespace(text[end] ?? "") &&
      text[end] !== "[" &&
      text[end] !== "]"
    ) {
      end++;
    }
    result.push({ kind: "text", text: text.slice(cursor, end) });
    cursor = end;
  }
  return result;
}

function parseInput(core: string): bigint | undefined {
  let start = 0;
  let end = core.length;
  while (start < end && isWhitespace(core[start] ?? "")) start++;
  while (end > start && isWhitespace(core[end - 1] ?? "")) end--;
  const value = core.slice(start, end);
  if (!NUMERIC_CORE.test(value)) return undefined;
  const prefix = value.slice(0, 2).toLowerCase();
  const radix = prefix === "0x" ? 16 : prefix === "0b" ? 2 : 10;
  const digits = radix === 10 ? value : value.slice(2);
  const marker = [...digits].findIndex((character) =>
    radix === 16 ? character === "p" || character === "P" : /[eEpP]/u.test(character),
  );
  const significandText = marker < 0 ? digits : digits.slice(0, marker);
  const exponentText = marker < 0 ? "" : digits.slice(marker + 1);
  const sign = significandText.startsWith("-") ? -1n : 1n;
  const unsigned = significandText.replace(/^[+-]/u, "");
  if (!unsigned || (radix === 2 && /[^01]/u.test(unsigned))) return undefined;
  let significand: bigint;
  try {
    significand = sign * BigInt(`${radix === 16 ? "0x" : radix === 2 ? "0b" : ""}${unsigned}`);
  } catch {
    return undefined;
  }
  let result = significand;
  if (marker >= 0) {
    if (radix === 2 && /[^01]/u.test(exponentText)) return undefined;
    const exponent = Number.parseInt(exponentText, radix);
    if (!Number.isSafeInteger(exponent) || exponent < 0 || exponent > 63) return undefined;
    const base = digits[marker]?.toLowerCase() === "p" ? 2n : 10n;
    result *= base ** BigInt(exponent);
  }
  return result >= I64_MIN && result <= I64_MAX ? result : undefined;
}

function isWhitespace(value: string): boolean {
  const point = value.codePointAt(0) ?? -1;
  return (
    (point >= 0x09 && point <= 0x0d) ||
    point === 0x20 ||
    point === 0x85 ||
    point === 0xa0 ||
    point === 0x1680 ||
    (point >= 0x2000 && point <= 0x200a) ||
    point === 0x2028 ||
    point === 0x2029 ||
    point === 0x202f ||
    point === 0x205f ||
    point === 0x3000
  );
}
