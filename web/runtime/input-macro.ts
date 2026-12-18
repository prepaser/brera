const MAX_STEPS = 1_024;
const MAX_CHARS = 64 * 1024;
const MAX_DEPTH = 16;
const MAX_REPEAT = 1_024;
const SKIP_MARKER = "\u0000";

export interface InputMacroStep {
  readonly value: string;
  readonly messageSkip: boolean;
}

export interface InputMacroWait {
  readonly kind: string;
  readonly timeoutMs: number | null;
  readonly stopMesskip?: boolean;
  readonly acceptInput: boolean;
}

export type InputMacroResult = "complete" | "primitive" | "timed" | "unavailable";

export function parseInputMacro(value: string): string[] {
  const steps = parseInputMacroSteps(value);
  if (steps.some((step) => step.messageSkip)) {
    throw new Error("input macro skip directive is unsupported");
  }
  return steps.map((step) => step.value);
}

export function parseInputMacroSteps(value: string): InputMacroStep[] {
  if (value.length > MAX_CHARS) throw new Error("input macro is too long");
  if (value.includes(SKIP_MARKER)) throw new Error("input macro contains a reserved character");
  if (!value.includes("(")) {
    const result = value.split(/\\n|\r\n?|\n/).map(parseSimplePiece);
    if (result.length > MAX_STEPS) throw new Error("input macro has too many inputs");
    return result;
  }
  const state = { chars: 0, steps: 0 };
  const expanded = parseSequence(value, 0, state);
  const result = expanded.split(/\r\n?|\n/).map(stripSkipMarker);
  if (result.length > MAX_STEPS) throw new Error("input macro has too many inputs");
  return result;
}

function stripSkipMarker(value: string): InputMacroStep {
  return {
    value: value.replaceAll(SKIP_MARKER, ""),
    messageSkip: value.includes(SKIP_MARKER),
  };
}

function parseSimplePiece(value: string): InputMacroStep {
  let expanded = "";
  for (let index = 0; index < value.length; index += 1) {
    const character = value[index]!;
    const next = value[index + 1];
    if (character === "\\" && next === "e") {
      expanded += SKIP_MARKER;
      index += 1;
    } else {
      expanded += character;
    }
  }
  return stripSkipMarker(expanded);
}

function parseSequence(value: string, depth: number, state: { chars: number; steps: number }): string {
  if (depth > MAX_DEPTH) throw new Error("input macro nesting is too deep");
  let result = "";
  let hasReturn = false;
  for (let index = 0; index < value.length;) {
    const character = value[index]!;
    if (character === ")") {
      if (depth > 0) throw new Error("input macro has an unmatched closing parenthesis");
      result += character;
      state.chars += 1;
      index += 1;
      if (state.chars > MAX_CHARS) throw new Error("expanded input macro is too long");
      continue;
    }
    if (character !== "(") {
      if (character === "\\") {
        const next = value[index + 1];
        if (next === undefined) {
          result += "\\";
          state.chars += 1;
          index += 1;
        } else if (next === "e") {
          result += `${SKIP_MARKER}\n`;
          state.chars += 2;
          hasReturn = true;
          index += 2;
        } else if (next === "\n") {
          index += 2;
        } else if (next === "n") {
          if (hasReturn) hasReturn = false;
          else {
            result += "\n";
            state.chars += 1;
          }
          index += 2;
        } else if (next === "r") {
          result += "\r";
          state.chars += 1;
          index += 2;
        } else {
          result += next;
          state.chars += 1;
          index += 2;
        }
      } else {
        result += character;
        state.chars += 1;
        index += 1;
      }
      if (state.chars > MAX_CHARS) throw new Error("expanded input macro is too long");
      continue;
    }

    let end = index + 1;
    let nested = 1;
    while (end < value.length && nested > 0) {
      if (value[end] === "\\") {
        end += 2;
        continue;
      }
      if (value[end] === "(") nested += 1;
      else if (value[end] === ")") nested -= 1;
      end += 1;
    }
    if (nested !== 0) throw new Error("input macro has an unmatched opening parenthesis");
    const group = parseSequence(value.slice(index + 1, end - 1), depth + 1, state);
    index = end;
    let repeat = 1;
    if (value[index] === "*") {
      const digitsStart = index + 1;
      let digitsEnd = digitsStart;
      while (digitsEnd < value.length && /[0-9]/.test(value[digitsEnd]!)) digitsEnd += 1;
      if (digitsEnd === digitsStart) throw new Error("input macro repeat count is invalid");
      const raw = value.slice(digitsStart, digitsEnd);
      repeat = Number(raw);
      if (!Number.isSafeInteger(repeat) || repeat > MAX_REPEAT) {
        throw new Error("input macro repeat count is too large");
      }
      index = digitsEnd;
    }
    if (group.length > 0 && repeat > 1) {
      state.chars += group.length * (repeat - 1);
      if (state.chars > MAX_CHARS) throw new Error("expanded input macro is too long");
    }
    for (let count = 0; count < repeat; count += 1) {
      state.steps += 1;
      if (state.steps > MAX_STEPS) throw new Error("input macro has too many expansion steps");
      result += group;
    }
  }
  return result;
}

export async function runInputMacroSteps(
  steps: readonly InputMacroStep[],
  currentWait: () => InputMacroWait | null,
  submit: (value: string, messageSkip: boolean) => Promise<void>,
  signal: AbortSignal,
  clearMessageSkip: () => Promise<void> = async () => {},
): Promise<InputMacroResult> {
  let messageSkipActive = false;
  const clear = async (): Promise<void> => {
    if (!messageSkipActive) return;
    messageSkipActive = false;
    await clearMessageSkip();
  };
  try {
    for (const step of steps) {
      signal.throwIfAborted();
      const boundary = macroInputBoundary(currentWait());
      if (boundary !== null) return boundary;
      if (step.messageSkip) messageSkipActive = true;
      await submit(step.value, step.messageSkip);
      if (!step.messageSkip) messageSkipActive = false;
      if (!step.messageSkip) continue;

      while (true) {
        signal.throwIfAborted();
        const wait = currentWait();
        if (!wait) {
          await clear();
          return "complete";
        }
        if (wait.timeoutMs !== null) {
          await clear();
          return "timed";
        }
        if (wait.stopMesskip || needsValue(wait.kind)) {
          await clear();
          if (wait.kind === "primitiveMouseKey") return "primitive";
          break;
        }
        if (!wait.acceptInput) {
          await clear();
          return macroInputBoundary(wait) ?? "unavailable";
        }
        if (wait.kind !== "anyKey" && wait.kind !== "enterKey") {
          await clear();
          break;
        }
        await submit("", true);
      }
    }
    return "complete";
  } finally {
    await clear();
  }
}

function macroInputBoundary(wait: InputMacroWait | null): InputMacroResult | null {
  if (!wait) return "complete";
  if (wait.timeoutMs !== null) return "timed";
  if (wait.kind === "primitiveMouseKey") return "primitive";
  return wait.acceptInput ? null : "unavailable";
}

function needsValue(kind: string): boolean {
  return kind === "integer" || kind === "string" || kind === "anyValue" ||
    kind === "primitiveMouseKey";
}
