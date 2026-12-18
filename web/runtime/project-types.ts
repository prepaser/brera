export interface MemoryOverlayBudget {
  readonly maxBytes: number;
  readonly maxEntries: number;
  readonly usedBytes: number;
  readonly usedEntries: number;
  adjust(bytes: number, entries: number): void;
}

export interface MemoryWriteOverlay {
  readonly files: Map<string, { path: string; data: Uint8Array }>;
  readonly deleted: Set<string>;
  readonly budget?: MemoryOverlayBudget;
}

export type MemoryOverlayListener = (paths: readonly string[]) => void;

export interface ResourceReloadTransaction {
  current(): boolean;
  commit(): boolean;
  rollback(): void;
}

export interface SpriteImage {
  url?: string;
  width: number;
  height: number;
  x: number;
  y: number;
  frames?: readonly SpriteImageFrame[];
  animationState?: () => { index: number; remaining: number } | null;
  sampleColor?: (x: number, y: number, signal?: AbortSignal) => Promise<number>;
}

export interface SpriteImageFrame {
  url: string;
  width: number;
  height: number;
  x: number;
  y: number;
  delay: number;
}

export interface BackgroundSpriteImage {
  name: string;
  url: string;
  baseWidth: number;
  baseHeight: number;
  x: number;
  y: number;
  width: number;
  height: number;
}
