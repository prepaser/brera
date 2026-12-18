import { consoleChoiceAtPoint } from "./console-hit-test.js";

export interface PrimitiveInput {
  eventType: number;
  value: number;
  x: number;
  y: number;
  mapColor: number;
  buttonValue: bigint;
  buttonText: string | null;
}

export type PrimitiveInputHandler = (input: PrimitiveInput, source?: PointerEvent) => void;
export type HotkeyInputHandler = (keyData: number, event: KeyboardEvent) => boolean;

export interface ClientBackgroundInput {
  buttonAt(x: number, y: number): number;
  select(button: number): void;
}

export class InputState {
  readonly #target: Window;
  readonly #console: HTMLElement;
  readonly #gameRoots: readonly HTMLElement[];
  readonly #held = new Set<number>();
  readonly #triggered = new Set<number>();
  readonly #physicalKeys = new Map<string, readonly number[]>();
  readonly #onPrimitiveInput: PrimitiveInputHandler | undefined;
  readonly #onHotkeyInput: HotkeyInputHandler | undefined;
  #clientBackground: ClientBackgroundInput | null = null;
  #clientX = 0;
  #clientY = 0;
  #pointerX = 0;
  #pointerY = 0;
  #hasPointer = false;
  #pointedChoice: HTMLButtonElement | null = null;
  #pointerInside = false;

  constructor(
    target: Window,
    consoleElement: HTMLElement,
    onPrimitiveInput?: PrimitiveInputHandler,
    onHotkeyInput?: HotkeyInputHandler,
    gameRoots: readonly HTMLElement[] = [consoleElement],
  ) {
    this.#target = target;
    this.#console = consoleElement;
    this.#gameRoots = gameRoots;
    this.#onPrimitiveInput = onPrimitiveInput;
    this.#onHotkeyInput = onHotkeyInput;
    target.addEventListener("keydown", this.#onKeyDown);
    target.addEventListener("keyup", this.#onKeyUp);
    target.addEventListener("pointerdown", this.#onPointerDown);
    target.addEventListener("pointerup", this.#onPointerUp);
    target.addEventListener("pointercancel", this.#onPointerCancel);
    target.addEventListener("pointermove", this.#onPointerMove);
    target.addEventListener("pointerout", this.#onPointerOut);
    target.addEventListener("wheel", this.#onWheel, { passive: true });
    target.addEventListener("blur", this.#clear);
  }

  keyState(keyCode: number, triggered: boolean): number {
    if (!this.#target.document.hasFocus() || keyCode < 0 || keyCode > 0xff) return 0;
    if (!triggered) return Number(this.#held.has(keyCode));
    if (!this.#triggered.delete(keyCode)) return 0;
    return Number(this.#held.has(keyCode));
  }

  mousePosition(dimension: "x" | "y"): number {
    const [x, y] = this.#clientPoint();
    return dimension === "x" ? x : y - this.#console.clientHeight;
  }

  hoveredButton(): string {
    if (!this.#hasPointer) return "";
    const top = this.#target.document.elementFromPoint?.(this.#pointerX, this.#pointerY);
    if (!top || !this.#gameRoots.some((root) => root.contains(top))) return "";
    const [x, y] = this.#relativePoint(this.#pointerX, this.#pointerY);
    if (
      (this.#clientBackground?.buttonAt(x, y) ?? -1) >= 0
    ) {
      return "";
    }
    return consoleChoiceAtPoint(this.#target.document, this.#pointerX, this.#pointerY, top,
      (choice) => (!choice.disabled || choice.dataset.pointable === "true") &&
        this.#gameRoots.some((root) => root.contains(choice)))?.dataset.input ?? "";
  }

  setClientBackground(clientBackground: ClientBackgroundInput | null): void {
    this.#clientBackground?.select(-1);
    this.#clientBackground = clientBackground;
    this.#updateClientBackground();
  }

  refreshPointer(): void {
    if (this.#pointerInside) this.#updateClientBackground();
    else this.#setPointedChoice(null);
  }

  dispose(): void {
    this.#target.removeEventListener("keydown", this.#onKeyDown);
    this.#target.removeEventListener("keyup", this.#onKeyUp);
    this.#target.removeEventListener("pointerdown", this.#onPointerDown);
    this.#target.removeEventListener("pointerup", this.#onPointerUp);
    this.#target.removeEventListener("pointercancel", this.#onPointerCancel);
    this.#target.removeEventListener("pointermove", this.#onPointerMove);
    this.#target.removeEventListener("pointerout", this.#onPointerOut);
    this.#target.removeEventListener("wheel", this.#onWheel);
    this.#target.removeEventListener("blur", this.#clear);
    this.#clear();
  }

  readonly #onKeyDown = (event: KeyboardEvent): void => {
    if (!this.#acceptKeyboard(event)) return;
    const keyCode = virtualKey(event);
    if (keyCode === null) return;
    const physical = physicalKey(event, keyCode);
    const keys = this.#physicalKeys.get(physical) ?? virtualKeys(event, keyCode);
    this.#physicalKeys.set(physical, keys);
    for (const key of keys) {
      if (!this.#held.has(key)) this.#triggered.add(key);
      this.#held.add(key);
    }
    this.#onPrimitiveInput?.({
      eventType: 3,
      value: keyCode,
      x: keyData(event, keyCode),
      y: 0,
      mapColor: 0,
      buttonValue: 0n,
      buttonText: null,
    });
    if (this.#onHotkeyInput?.(keyData(event, keyCode), event)) event.preventDefault();
  };

  readonly #onKeyUp = (event: KeyboardEvent): void => {
    const keyCode = virtualKey(event);
    if (keyCode === null) return;
    const physical = physicalKey(event, keyCode);
    const keys = this.#physicalKeys.get(physical) ?? virtualKeys(event, keyCode);
    this.#physicalKeys.delete(physical);
    for (const key of keys) {
      if (![...this.#physicalKeys.values()].some((held) => held.includes(key))) this.#held.delete(key);
    }
  };

  readonly #onPointerDown = (event: PointerEvent): void => {
    this.#trackPointer(event);
    if (!this.#acceptPointer(event)) return;
    this.#pointerInside = true;
    this.#updatePointer(event);
    const keyCode = pointerVirtualKey(event.button);
    if (keyCode === null) return;
    if (!this.#held.has(keyCode)) this.#triggered.add(keyCode);
    this.#held.add(keyCode);
    const [x, y] = this.#clientPoint();
    const mapColor =
      this.#clientBackground?.buttonAt(x, y) ?? -1;
    const button = mapColor < 0 ? this.#hoveredInput() : null;
    this.#onPrimitiveInput?.({
      eventType: 1,
      value: mouseButton(event.button),
      ...this.#pointerResult(),
      mapColor,
      buttonValue: button?.value ?? 0n,
      buttonText: button?.text ?? null,
    }, event);
  };

  readonly #onPointerUp = (event: PointerEvent): void => {
    this.#trackPointer(event);
    if (this.#acceptPointer(event)) this.#updatePointer(event);
    const keyCode = pointerVirtualKey(event.button);
    if (keyCode !== null) this.#held.delete(keyCode);
  };

  readonly #onPointerCancel = (): void => {
    this.#clearPointer();
    for (const keyCode of POINTER_KEY_CODES) {
      this.#held.delete(keyCode);
      this.#triggered.delete(keyCode);
    }
  };

  readonly #onPointerOut = (event: PointerEvent): void => {
    if (event.relatedTarget === null) this.#clearPointer();
  };

  readonly #onPointerMove = (event: PointerEvent): void => {
    this.#trackPointer(event);
    if (!this.#acceptPointer(event)) {
      this.#pointerInside = false;
      this.#clientBackground?.select(-1);
      this.#setPointedChoice(null);
      return;
    }
    this.#pointerInside = true;
    this.#updatePointer(event);
    this.#updateClientBackground();
  };

  readonly #onWheel = (event: WheelEvent): void => {
    this.#trackPointer(event);
    if (event.deltaY === 0 || !this.#acceptPointer(event)) return;
    this.#clientX = event.clientX;
    this.#clientY = event.clientY;
    this.#onPrimitiveInput?.({
      eventType: 2,
      value: -Math.sign(event.deltaY) * 120,
      ...this.#pointerResult(),
      mapColor: 0,
      buttonValue: 0n,
      buttonText: null,
    });
  };

  readonly #clear = (): void => {
    this.#clearPointer();
    this.#held.clear();
    this.#triggered.clear();
    this.#physicalKeys.clear();
  };

  #clearPointer(): void {
    this.#hasPointer = false;
    this.#pointerInside = false;
    this.#clientBackground?.select(-1);
    this.#setPointedChoice(null);
  }

  #updatePointer(event: PointerEvent): void {
    this.#clientX = event.clientX;
    this.#clientY = event.clientY;
  }

  #trackPointer(event: MouseEvent): void {
    this.#pointerX = event.clientX;
    this.#pointerY = event.clientY;
    this.#hasPointer = true;
  }

  #acceptPointer(event: Event): boolean {
    return this.#gameRoots.some((root) => event.composedPath().includes(root));
  }

  #acceptKeyboard(event: KeyboardEvent): boolean {
    if (this.#acceptPointer(event)) return true;
    const target = event.target;
    if (!(target instanceof Element)) return true;
    return !target.closest(
      "#extension-panel, .extension-dialog, input, textarea, select, button, a[href], summary, [contenteditable='true'], [tabindex], [role='button'], [role='separator']",
    );
  }

  #updateClientBackground(): void {
    const [x, y] = this.#clientPoint();
    const button = this.#clientBackground?.buttonAt(x, y) ?? -1;
    this.#clientBackground?.select(button);
    const top = this.#target.document.elementFromPoint?.(this.#clientX, this.#clientY);
    const choice = button < 0 ? consoleChoiceAtPoint(this.#target.document, this.#clientX, this.#clientY, top,
      (candidate) => !candidate.disabled || candidate.dataset.primitiveActive === "true") : null;
    this.#setPointedChoice(choice && (choice.disabled || top?.closest("button.console-choice") !== choice) ? choice : null);
  }

  #setPointedChoice(choice: HTMLButtonElement | null): void {
    if (choice === this.#pointedChoice) return;
    if (this.#pointedChoice) {
      this.#pointedChoice.classList.remove("choice-pointing");
      this.#pointedChoice.dispatchEvent(new Event("pointerleave"));
    }
    this.#pointedChoice = choice;
    if (choice) {
      choice.classList.add("choice-pointing");
      choice.dispatchEvent(new Event("pointerenter"));
    }
  }

  #clientPoint(): readonly [number, number] {
    return this.#relativePoint(this.#clientX, this.#clientY);
  }

  #relativePoint(clientX: number, clientY: number): readonly [number, number] {
    const rect = this.#console.getBoundingClientRect();
    return [
      Math.trunc(clientX - rect.left - this.#console.clientLeft),
      Math.trunc(clientY - rect.top - this.#console.clientTop),
    ];
  }

  #pointerResult(): Pick<PrimitiveInput, "x" | "y"> {
    return {
      x: this.mousePosition("x"),
      y: this.mousePosition("y"),
    };
  }

  #hoveredInput(): { value: bigint; text: string | null } | null {
    const choice = consoleChoiceAtPoint(this.#target.document, this.#clientX, this.#clientY, undefined,
      (candidate) => !candidate.disabled || candidate.dataset.primitiveActive === "true");
    if (!choice || choice.dataset.input === undefined) return null;
    return choice.dataset.inputType === "int"
      ? { value: BigInt(choice.dataset.input), text: null }
      : { value: 0n, text: choice.dataset.input };
  }
}

function virtualKey(event: KeyboardEvent): number | null {
  const keyCode = event.keyCode;
  if (keyCode >= 0xa0 && keyCode <= 0xa5) return 0x10 + Math.floor((keyCode - 0xa0) / 2);
  if (Number.isInteger(keyCode) && keyCode > 0 && keyCode <= 0xff) return keyCode;
  if (event.key.length === 1) {
    const value = event.key.toUpperCase().charCodeAt(0);
    if (value >= 0x30 && value <= 0x5a) return value;
  }
  return KEY_CODES[event.key] ?? null;
}

function physicalKey(event: KeyboardEvent, keyCode: number): string {
  return event.code && event.code !== "Unidentified" ? event.code : `${keyCode}:${event.location}`;
}

function virtualKeys(event: KeyboardEvent, keyCode: number): readonly number[] {
  if (keyCode < 0x10 || keyCode > 0x12) return [keyCode];
  if (event.keyCode >= 0xa0 && event.keyCode <= 0xa5) return [keyCode, event.keyCode];
  const side = event.location || (event.code.endsWith("Left") ? 1 : event.code.endsWith("Right") ? 2 : 0);
  return side === 1 || side === 2 ? [keyCode, 0xa0 + (keyCode - 0x10) * 2 + side - 1] : [keyCode];
}

function pointerVirtualKey(button: number): number | null {
  return POINTER_KEY_CODES[button] ?? null;
}

const POINTER_KEY_CODES = [1, 4, 2, 5, 6] as const;

function mouseButton(button: number): number {
  return [0x10_0000, 0x40_0000, 0x20_0000, 0x80_0000, 0x100_0000][button] ?? 0;
}

function keyData(event: KeyboardEvent, keyCode: number): number {
  return (
    keyCode |
    (event.shiftKey ? 0x1_0000 : 0) |
    (event.ctrlKey ? 0x2_0000 : 0) |
    (event.altKey ? 0x4_0000 : 0)
  );
}

const KEY_CODES: Readonly<Record<string, number>> = {
  Backspace: 0x08,
  Tab: 0x09,
  Enter: 0x0d,
  Shift: 0x10,
  Control: 0x11,
  Alt: 0x12,
  Escape: 0x1b,
  " ": 0x20,
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  Insert: 0x2d,
  Delete: 0x2e,
};
