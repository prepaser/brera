export function consoleChoiceAtPoint(
  document: Document,
  x: number,
  y: number,
  target?: Element | null,
  eligible: (choice: HTMLButtonElement) => boolean = (choice) => !choice.disabled,
): HTMLButtonElement | null {
  const top = target ?? document.elementFromPoint?.(x, y);
  if (!top) return null;
  const direct = top.closest<HTMLButtonElement>("button.console-choice");
  if (direct && eligible(direct)) return direct;
  if (!top.closest(".console-division")) return null;
  for (const element of document.elementsFromPoint?.(x, y) ?? []) {
    const choice = element.closest<HTMLButtonElement>("button.console-choice");
    if (choice && eligible(choice)) return choice;
  }
  return null;
}
