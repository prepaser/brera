import type { RuntimeValue, VmEvent } from "./protocol.js";
import type { MouseInputSubmission, RuntimeState } from "./runtime-types.js";

type InputKind = Extract<VmEvent, { type: "needInput" }>["kind"];
type InputEvent = Extract<VmEvent, { type: "needInput" }>;

export function canSubmitMouseInput(
  state: RuntimeState,
  event: InputEvent | null,
  mouse: MouseInputSubmission,
): boolean {
  return (
    state === "waitingInput" &&
    event !== null &&
    (event.canClick || (mouse.button === 3 && mouse.selectedText !== null))
  );
}

export function inputValue(kind: InputKind | null, value: string): RuntimeValue {
  if (kind === "integer") {
    const integer = value.replace(/^[\t-\r ]+|[\t-\r ]+$/g, "");
    if (/^[-+]?\d+$/.test(integer)) return { type: "int", value: BigInt(integer) };
  }
  return { type: "string", value };
}

export function inputEcho(mouse: MouseInputSubmission | undefined): boolean {
  return mouse?.selectedText != null;
}
