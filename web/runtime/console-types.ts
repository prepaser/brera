import type { OutputOp, RuntimeValue } from "./protocol.js";

export interface ConsoleLine {
  id: number;
  text: string;
  segments: readonly ConsoleSegment[];
  alignment: "LEFT" | "CENTER" | "RIGHT";
  noBreak: boolean;
  single: boolean;
  transient: boolean;
}

export interface ConsoleSegment {
  text: string;
  column?: Extract<OutputOp, { op: "column" }>;
  columnInset?: number;
  color?: number;
  background?: number;
  buttonColor?: number;
  font?: string;
  style?: number;
  noBreak?: boolean;
  position?: number;
  input?: RuntimeValue;
  inputGeneration?: string;
  buttonGroup?: number;
  plain?: boolean;
  image?: ConsoleImage;
  space?: ConsoleLength;
  rectangle?: ConsoleRectangle;
  division?: ConsoleDivision;
  tooltip?: ConsoleTooltip;
}

export interface ConsoleTooltip {
  content: string;
  image: boolean;
  custom: boolean;
  foreground: number;
  background: number;
  delay: number;
  duration: number;
  font: string;
  fontSize: number;
  format: number;
}

export interface ConsoleLength {
  value: number;
  pixels: boolean;
}

export interface ConsoleRectangle {
  x: ConsoleLength;
  y: ConsoleLength;
  width: ConsoleLength;
  height: ConsoleLength;
  color: number;
  buttonColor: number;
}

export interface ConsoleDivision {
  x: ConsoleLength;
  y: ConsoleLength;
  width: ConsoleLength;
  height: ConsoleLength;
  depth: number;
  color?: number;
  relative: boolean;
  margin: readonly ConsoleLength[];
  padding: readonly ConsoleLength[];
  border: readonly ConsoleLength[];
  radius: readonly ConsoleLength[];
  borderColors: readonly (number | undefined)[];
  head: string;
  lines: readonly ConsoleLine[];
}


export interface ConsoleImage {
  source: string;
  buttonSource?: string;
  mappingSource?: string;
  height: number;
  heightPx: boolean;
  width: number;
  widthPx: boolean;
  y: number;
  yPx: boolean;
}

export interface ResolvedConsoleImage {
  url?: string;
  width: number;
  height: number;
  x: number;
  y: number;
  frames?: readonly ResolvedConsoleImageFrame[];
  animationState?: () => { index: number; remaining: number } | null;
  sampleColor?: (x: number, y: number, signal?: AbortSignal) => Promise<number>;
}

export interface ResolvedConsoleImageFrame {
  url: string;
  width: number;
  height: number;
  x: number;
  y: number;
  delay: number;
}

export interface ConsoleSnapshot {
  version: 1;
  columns: number;
  maxLog: number;
  nextId: number;
  history: ConsoleLine[];
  open: ConsoleSegment[];
  redraw: boolean;
  style: number;
  noBreak: boolean;
  alignment: ConsoleLine["alignment"];
  pendingChoices: ConsoleSegment[];
  activeChoiceGeneration: string | null;
  choicesClickable: boolean;
  choiceInputContext?: string;
  temporaryLineId: number | null;
  island: ConsoleSnapshot | null;
  color?: number;
  background?: number;
  buttonColor?: number;
  surfaceBackground?: number;
  font?: string;
  position?: number;
  tooltip?: ConsoleTooltip;
  buttonGroup?: { id: number; value: RuntimeValue };
  nextButtonGroup: number;
}
