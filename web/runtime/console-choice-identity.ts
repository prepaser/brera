import type { ConsoleSegment } from "./console-types.js";

const identities = new WeakMap<ConsoleSegment, object>();

export function consoleChoiceIdentity(segment: ConsoleSegment): object {
  return identities.get(segment) ?? segment;
}

export function setConsoleChoiceIdentity(segment: ConsoleSegment, original: ConsoleSegment): void {
  identities.set(segment, consoleChoiceIdentity(original));
}
