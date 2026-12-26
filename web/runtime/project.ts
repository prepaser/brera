import type {
  GraphicsReadCache,
  GraphicsCommand,
  RuntimeValue,
} from "./protocol.js";
import {
  LocalFileProvider,
  normalizePath,
  resolveRelativePath,
  type FileProvider,
  type ResourceInventory,
} from "./provider.js";
import { caseFoldPath, foldPath } from "./provider-paths.js";
import { decodeProjectText } from "./text-codec.js";
import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";
import {
  MAX_PROJECT_DIRECTORIES,
  MAX_PROJECT_FILES,
  parentPath,
} from "./project-scan.js";
import type {
  BackgroundSpriteImage,
  MemoryOverlayListener,
  MemoryWriteOverlay,
  ResourceReloadTransaction,
  SpriteImage,
  SpriteImageFrame,
} from "./project-types.js";
import {
  animationState,
  currentFrame,
  clipSpriteFrame,
  isResourcePath,
  parseSpriteInteger,
  spriteFrameMetadata,
} from "./project-sprite.js";
import type { SpriteFrameMetadata } from "./project-sprite.js";
import {
  argb,
  blendBlueMask,
  cbgDepth,
  colorArgb,
  dashPattern,
  graphicsCanvasFont,
  graphicsFontSize,
  graphicsFontStyle,
  graphicsId,
  graphicsInt32,
  graphicsSavePath,
  isIdentityColorMatrix,
  pixelColor,
  point,
  rectangle,
  transformedGraphicsRegion,
  transformedDestination,
  yieldGraphics,
} from "./project-graphics.js";
import type { GraphicsFont } from "./project-graphics.js";
import {
  MAX_SOUND_CHANNELS,
  audioMime,
  releaseAudio,
  setAudioVolume,
  soundRepeat,
  stopAudio,
  volume,
  wavDecodedSamples,
} from "./project-audio.js";
import type { AudioHandle } from "./project-audio.js";
import {
  graphicsDimensionsAllowed,
  imageDecodeBytes,
  imageDimensionsAllowed,
  imageMime,
  MAX_GRAPHICS_PIXELS,
} from "./project-media.js";
import {
  ProjectFileStore,
} from "./project-file.js";
import {
  createMemoryWriteOverlay,
  memoryOverlayListeners,
} from "./project-memory-overlay.js";
import {
  MAX_RESOURCE_DIRECTORIES,
  MAX_RESOURCE_FILES,
} from "./resource-limits.js";
import { spriteKey } from "./sprite-key.js";
import { ImageMapCache, ImageMapSourceUnavailable, type ImageMapSource } from "./project-image-map-cache.js";
import { decodeImageArgbRegion, type ImageArgbRegion } from "./project-image-map.js";
import { ClientBackgroundBitmapCache, type ClientBackgroundBitmapLease } from "./project-client-background-cache.js";
export type {
  BackgroundSpriteImage,
  MemoryOverlayBudget,
  MemoryOverlayListener,
  MemoryWriteOverlay,
  ResourceReloadTransaction,
  SpriteImage,
  SpriteImageFrame,
} from "./project-types.js";

const MAX_FONT_FILES = 128;
const MAX_FONT_BYTES = 64 * 1024 * 1024;
const MAX_FONT_ALIASES = 512;
const MAX_FONT_ALIAS_BYTES = 256 * 1024 * 1024;
const MAX_GRAPHICS_TOTAL_PIXELS = MAX_GRAPHICS_PIXELS * 2;
const MAX_GRAPHICS_BUFFERS = 32;
const MAX_GENERATED_SPRITE_URLS = 128;
const MAX_GENERATED_SPRITE_PIXELS = MAX_GRAPHICS_TOTAL_PIXELS;
const MAX_GENERATED_SPRITE_BYTES = 64 * 1024 * 1024;
const MAX_SVG_BYTES = 16 * 1024 * 1024;
const MAX_SPRITE_ANIMATION_FRAMES = 128;
const MAX_CLIENT_BACKGROUND_LAYERS = 256;
const MAX_CLIENT_BACKGROUND_BITMAPS = 32;
const MAX_CLIENT_BACKGROUND_BITMAP_PIXELS = MAX_GRAPHICS_TOTAL_PIXELS;
const MAX_CLIENT_BACKGROUND_PLANE_PIXELS = MAX_GRAPHICS_TOTAL_PIXELS * 2;
const MAX_AUDIO_BUFFER_SAMPLES = 16 * 1024 * 1024;
const AUDIO_CONTEXT_START_TIMEOUT_MS = 1500;

export class ClientBackgroundPlaneBudgetError extends Error {
  constructor() {
    super(`client background plane pixel limit (${MAX_CLIENT_BACKGROUND_PLANE_PIXELS}) is exhausted`);
  }
}

function bitmapCacheKey(path: string): string {
  return normalizePath(path);
}

type SpriteBudget = { maps: ImageMapCache };
type SpriteDimensionsCache = Map<string, Promise<readonly [number, number] | null>>;
type ProjectFont = { faces: { face: FontFace; family: string }[] };

interface SpriteLookupTicket {
  guard: ReplaySpriteGuard | null;
}

interface ReplaySpriteGuard {
  budget: SpriteBudget;
  sourceGeneration: number;
  candidateBudget: SpriteBudget;
  candidateSourceGeneration: number;
  positions: Map<string, { x: number; y: number }>;
  animations: Map<string, number>;
  status: "pending" | "commit" | "rollback";
  done: Promise<void>;
  settle(): void;
}


type ClientBackgroundCache = ClientBackgroundBitmapCache;
type ResourceRenderState = { budget: SpriteBudget; cache: ClientBackgroundCache; sourceGeneration: number };

function clientBackgroundCache(): ClientBackgroundCache {
  return new ClientBackgroundBitmapCache(MAX_CLIENT_BACKGROUND_BITMAPS, MAX_CLIENT_BACKGROUND_BITMAP_PIXELS, encodedImageDimensions, true);
}

async function withLinkedAbortSignal<T>(
  owner: AbortSignal,
  caller: AbortSignal | undefined,
  operation: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const linked = linkAbortSignals(owner, caller);
  try {
    linked.signal.throwIfAborted();
    return await operation(linked.signal);
  } finally {
    linked.cleanup();
  }
}

export {
  MAX_PROJECT_DIRECTORIES,
  MAX_PROJECT_FILES,
  MAX_PROJECT_SCAN_ENTRIES,
  MAX_PROJECT_SOURCE_BYTES,
  scanLocalBundle,
  scanLocalProject,
  scanProviderBundle,
  scanProviderBundleSnapshot,
  type ProjectScanResult,
} from "./project-scan.js";
export { MAX_RESOURCE_DIRECTORIES, MAX_RESOURCE_FILES } from "./resource-limits.js";
export {
  createMemoryOverlayBudget,
  createMemoryWriteOverlay,
  memoryOverlayUsage,
  replaceMemoryWriteOverlay,
  MAX_MEMORY_OVERLAY_BYTES,
  MAX_MEMORY_OVERLAY_ENTRIES,
  MAX_MEMORY_OVERLAY_BUDGET_BYTES,
  MAX_MEMORY_OVERLAY_BUDGET_ENTRIES,
} from "./project-memory-overlay.js";
export { ProjectFileStore } from "./project-file.js";
export { spriteKey } from "./sprite-key.js";

function restoreSpriteCache<T>(target: Map<string, Promise<T | null>>, saved: ReadonlyMap<string, Promise<T | null>>): void {
  target.clear();
  for (const [key, promise] of saved) {
    target.set(key, promise);
    // Detached reads may have failed while the candidate owned the cache.
    const evict = () => {
      if (target.get(key) === promise) target.delete(key);
    };
    void promise.then(value => {
      if (value === null) evict();
    }, evict);
  }
}

export class ProjectHost {
  readonly #files: ProjectFileStore;
  readonly #overlay: MemoryWriteOverlay;
  readonly #overlayListener: MemoryOverlayListener;
  #bgm: AudioHandle | null = null;
  #audioContext: AudioContext | null = null;
  #audioBufferSamples = 0;
  readonly #soundSlots: Array<AudioHandle | null> = Array.from(
    { length: MAX_SOUND_CHANNELS },
    () => null,
  );
  readonly #graphics = new Map<number, GraphicsBuffer>();
  readonly #graphicsFileBitmaps = new Map<
    string,
    Promise<ImageBitmap | null>
  >();
  readonly #graphicsFileBitmapPixels = new Map<string, number>();
  readonly #pendingGraphicsFileBitmaps = new Set<string>();
  #clientBackgroundCache = clientBackgroundCache();
  #retainedClientBackgroundCache: ClientBackgroundCache | null = null;
  #resourceRenderState: ResourceRenderState | null = null;
  readonly #dynamicSprites = new Map<string, DynamicSprite>();
  #nextSpriteGeneration = 1;
  readonly #spriteGenerations = new Map<string, number>();
  readonly #retiredSprites = new Map<number, RetiredSprite>();
  readonly #retainedSpriteGenerations = new Set<number>();
  readonly #disposedStaticSprites = new Set<string>();
  #disposedClientBackgroundSprites = new WeakSet<CbgSprite>();
  readonly #generatedSpriteUrls = new Map<
    string,
    { readonly pixels: number; readonly bytes: number; readonly budget: SpriteBudget | null }
  >();
  readonly #spriteReservations = new Map<SpriteBudget | null, { pixels: number; count: number }>();
  #spriteBudget: SpriteBudget;
  #previousSpriteBudget: SpriteBudget | null = null;
  readonly #dynamicSpriteImages = new Map<
    string,
    Promise<SpriteImage | null>
  >();
  readonly #graphicsImages = new Map<number, Promise<SpriteImage | null>>();
  readonly #fontFaces = new Set<FontFace>();
  readonly #fontFamilies = new Set<string>();
  readonly #fontAvailability = new Map<string, boolean>();
  readonly #cbgLayers: ClientBackgroundLayer[] = [];
  #cbgRenderTail: Promise<void> = Promise.resolve();
  #cbgButtonMap: number | null = null;
  #cbgInvalidator: ((resetSelection?: boolean) => void) | null = null;
  #imageInvalidator: (() => void) | null = null;
  #cbgOrder = 0;
  readonly #resolvedSprites = new Map<string, Promise<SpriteMetadata | null>>();
  readonly #spriteLookupTickets = new WeakMap<Promise<SpriteMetadata | null>, SpriteLookupTicket>();
  #spriteLookupController = new AbortController();
  #replaySpriteGuard: ReplaySpriteGuard | null = null;
  readonly #settledSprites = new WeakMap<Promise<SpriteMetadata | null>, SpriteMetadata | null>();
  readonly #spritePositionOverrides = new Map<
    string,
    { x: number; y: number }
  >();
  readonly #spriteAnimationStarts = new Map<string, number>();
  #spriteDeclarations: Promise<
    ReadonlyMap<string, readonly SpriteDeclaration[]>
  > | null = null;
  #spriteDimensions: SpriteDimensionsCache = new Map();
  readonly #spriteImages = new Map<string, Promise<SpriteImage | null>>();
  readonly #resourceMutationSpriteImages = new Map<
    string,
    Promise<SpriteImage | null>
  >();
  readonly #staticSpriteFrames = new WeakMap<SpriteImageFrame, SpriteFrameMetadata>();
  #resourceMutations = 0;
  #resourceMutationGeneration = 0;
  #spriteSourceGeneration = 0;
  #nextSpriteSourceGeneration = 1;
  #memoryOverlayGeneration = 0;
  #bgmVolume = 1;
  #soundVolume = 1;
  #bgmGeneration = 0;
  #soundGeneration = 0;
  readonly #pendingBgm = new Set<AudioHandle>();
  readonly #pendingSounds = new Set<AudioHandle>();
  readonly #disposeController = new AbortController();
  #lifecycleEpoch = 0;

  constructor(
    provider: FileProvider,
    memoryOnly: () => boolean,
    overlay: MemoryWriteOverlay = createMemoryWriteOverlay(),
  ) {
    this.#overlay = overlay;
    this.#overlayListener = (paths) => this.invalidateMemoryOverlay(paths);
    memoryOverlayListeners(overlay).add(this.#overlayListener);
    this.#files = new ProjectFileStore(provider, memoryOnly, overlay, {
      invalidatePath: (path) => this.invalidateGraphicsFile(path),
      beginResourceMutation: () => this.beginResourceMutation(),
      endResourceMutation: (committed) => this.endResourceMutation(committed),
    });
    this.#spriteBudget = this.createSpriteBudget();
  }

  private createSpriteBudget(): SpriteBudget {
    return { maps: new ImageMapCache((path, signal) => this.readFile(path, signal)) };
  }

  get resourceMutationGeneration(): number {
    return this.#resourceMutationGeneration;
  }

  async loadFonts(signal?: AbortSignal): Promise<number> {
    const faces = await this.readFonts(signal);
    signal?.throwIfAborted();
    const fonts = globalThis.document?.fonts;
    if (!fonts || this.#disposeController.signal.aborted) return 0;
    for (const font of faces) {
      for (const { face, family } of font.faces) {
        fonts.add(face);
        this.#fontFaces.add(face);
        this.#fontFamilies.add(family);
      }
    }
    if (faces.length) this.#fontAvailability.clear();
    return faces.length;
  }

  private async readFonts(signal?: AbortSignal): Promise<ProjectFont[]> {
    const epoch = this.#lifecycleEpoch;
    signal?.throwIfAborted();
    if (!globalThis.document?.fonts || typeof FontFace === "undefined" || this.#disposeController.signal.aborted) return [];
    try {
      return await withLinkedAbortSignal(this.#disposeController.signal, signal, async (operationSignal) => {
        const { paths, found } = await this.listFiles("font", true, {
          directories: MAX_RESOURCE_DIRECTORIES,
          files: MAX_RESOURCE_FILES,
        }, operationSignal, true);
        if (epoch !== this.#lifecycleEpoch) return [];
        operationSignal.throwIfAborted();
        if (!found) return [];
        const fontPaths = paths.filter((path) => /\.(?:otf|ttf)$/i.test(path));
        if (fontPaths.length > MAX_FONT_FILES) throw new Error(`project has more than ${MAX_FONT_FILES} font files`);
        const fonts: ProjectFont[] = [];
        let bytes = 0;
        let aliasCount = 0;
        let aliasBytes = 0;
        for (const path of fontPaths) {
          const data = await this.readFile(path, operationSignal);
          if (epoch !== this.#lifecycleEpoch) return [];
          operationSignal.throwIfAborted();
          if (!data) continue;
          bytes += data.byteLength;
          if (bytes > MAX_FONT_BYTES) throw new Error(`project fonts exceed ${MAX_FONT_BYTES} bytes`);
          const families = sfntFamilies(data);
          if (!families.length) continue;
          const buffer = data.slice().buffer as ArrayBuffer;
          const descriptors = sfntDescriptors(data);
          const faces: ProjectFont["faces"] = [];
          for (const [index, family] of families.entries()) {
            if (index > 0) {
              if (aliasCount >= MAX_FONT_ALIASES || aliasBytes + data.byteLength > MAX_FONT_ALIAS_BYTES) continue;
            }
            try {
              const face = await abortableHostWait(new FontFace(family, buffer, descriptors).load(), operationSignal);
              if (epoch !== this.#lifecycleEpoch) return [];
              operationSignal.throwIfAborted();
              faces.push({ face, family });
              if (index > 0) {
                aliasCount += 1;
                aliasBytes += data.byteLength;
              }
            } catch {
              operationSignal.throwIfAborted();
            }
          }
          if (faces.length) fonts.push({ faces });
        }
        return fonts;
      });
    } catch (error) {
      if (epoch !== this.#lifecycleEpoch) return [];
      throw error;
    }
  }

  fontAvailable(name: string): boolean {
    if (!name) return false;
    if (/^(serif|sans-serif|monospace|cursive|fantasy|system-ui)$/i.test(name)) return true;
    if ([...this.#fontFamilies].some((family) => family.toLowerCase() === name.toLowerCase())) return true;
    const document_ = globalThis.document;
    if (!document_?.createElement) return document_?.fonts.check(`16px ${JSON.stringify(name)}`) ?? true;
    if (document_.fonts && Symbol.iterator in document_.fonts) {
      for (const face of document_.fonts) {
        if (face.status === "loaded" && face.family.replace(/^["\']|["\']$/g, "").toLowerCase() === name.toLowerCase()) return true;
      }
    }
    const key = name.toLowerCase();
    const cached = this.#fontAvailability.get(key);
    if (cached !== undefined) return cached;
    const context = document_.createElement("canvas").getContext("2d");
    if (!context) return false;
    const sample = "mmmmmmmmmmlliWW@#한글";
    const available = ["monospace", "sans-serif", "serif"].some((fallback) => {
      context.font = `72px ${fallback}`;
      const baseline = context.measureText(sample).width;
      context.font = `72px ${JSON.stringify(name)}, ${fallback}`;
      return context.measureText(sample).width !== baseline;
    });
    if (this.#fontAvailability.size >= 256) this.#fontAvailability.delete(this.#fontAvailability.keys().next().value!);
    this.#fontAvailability.set(key, available);
    return available;
  }

  createSaveHeaderReader() {
    const read = this.#files.createSaveHeaderReader();
    return (path: string, signal: AbortSignal) => withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (linked) => abortableHostWait(read(path, linked), linked),
    );
  }

  async readFile(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => abortableHostWait(
        this.#files.readFile(path, operationSignal),
        operationSignal,
      ),
    );
  }

  async fileExists(path: string, signal?: AbortSignal): Promise<boolean> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => abortableHostWait(this.#files.fileExists(path, operationSignal), operationSignal),
    );
  }

  async directoryExists(path: string, signal?: AbortSignal): Promise<boolean> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => abortableHostWait(this.#files.directoryExists(path, operationSignal), operationSignal),
    );
  }

  async listFiles(
    path: string,
    recursive: boolean,
    limits: { readonly directories: number; readonly files: number } = {
      directories: MAX_PROJECT_DIRECTORIES,
      files: MAX_PROJECT_FILES,
    },
    signal?: AbortSignal,
    inventory = false,
  ): Promise<{ paths: string[]; found: boolean }> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => abortableHostWait(
        this.#files.listFiles(path, recursive, limits, operationSignal, inventory),
        operationSignal,
      ),
    );
  }

  async writeFile(
    path: string,
    data: Uint8Array,
    signal?: AbortSignal,
  ): Promise<void> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => this.#files.writeFile(path, data, operationSignal),
    );
  }

  async writeFileIfCurrent(
    path: string,
    data: Uint8Array,
    expected: Uint8Array | null,
    signal?: AbortSignal,
  ): Promise<boolean> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => this.#files.writeFileIfCurrent(path, data, expected, operationSignal),
    );
  }

  async readFileForWrite(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => this.#files.readFileForWrite(path, operationSignal),
    );
  }

  async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    return withLinkedAbortSignal(
      this.#disposeController.signal,
      signal,
      (operationSignal) => this.#files.deleteFile(path, operationSignal),
    );
  }

  async audio(
    command:
      | "playBgm"
      | "playSound"
      | "stopBgm"
      | "stopSound"
      | "setBgmVolume"
      | "setSoundVolume",
    path: string | null,
    value: bigint | number | null,
    signal?: AbortSignal,
  ): Promise<number> {
    signal?.throwIfAborted();
    switch (command) {
      case "playBgm": {
        const epoch = this.#lifecycleEpoch;
        this.cancelPendingBgm();
        const generation = this.#bgmGeneration;
        const handle = await this.play(
          path,
          true,
          "bgm",
          epoch,
          generation,
          signal,
        );
        if (!handle) return 0;
        if (
          signal?.aborted ||
          epoch !== this.#lifecycleEpoch ||
          generation !== this.#bgmGeneration
        ) {
          stopAudio(handle);
          return 0;
        }
        setAudioVolume(handle, this.#bgmVolume);
        const previous = this.#bgm;
        this.#bgm = handle;
        if (previous) stopAudio(previous);
        return 1;
      }
      case "playSound": {
        const epoch = this.#lifecycleEpoch;
        const generation = this.#soundGeneration;
        const repeat = soundRepeat(value);
        const attempt = repeat > 1
          ? await this.playRepeated(path, repeat, epoch, generation, signal)
          : undefined;
        let handle: AudioHandle | null;
        if (attempt === undefined || (attempt !== null && "data" in attempt)) {
          handle = await this.play(
            path,
            repeat === -1,
            "sound",
            epoch,
            generation,
            signal,
            attempt && "data" in attempt ? attempt.data : undefined,
          );
        } else handle = attempt;
        if (!handle) return 0;
        if (
          signal?.aborted ||
          epoch !== this.#lifecycleEpoch ||
          generation !== this.#soundGeneration
        ) {
          stopAudio(handle);
          return 0;
        }
        setAudioVolume(handle, this.#soundVolume);
        this.assignSoundSlot(handle);
        if (handle.source) {
          const continuous = handle;
          handle.ended = () => {
            this.releaseSoundSlot(continuous);
            releaseAudio(continuous);
          };
          handle.source.onended = handle.ended;
          return 1;
        }
        let remaining = repeat > 1 ? repeat : 1;
        handle.ended = () => {
          if (handle.cancelled) return;
          remaining -= 1;
          if (remaining > 0) {
            handle.audio.currentTime = 0;
            void handle.audio.play().catch(() => {
              if (handle.cancelled) return;
              this.releaseSoundSlot(handle);
              stopAudio(handle);
            });
          } else {
            this.releaseSoundSlot(handle);
            releaseAudio(handle);
          }
        };
        handle.audio.addEventListener("ended", handle.ended);
        return 1;
      }
      case "stopBgm":
        this.stopBgm();
        return 1;
      case "stopSound":
        this.stopSounds();
        return 1;
      case "setBgmVolume":
        this.#bgmVolume = volume(value);
        if (this.#bgm) setAudioVolume(this.#bgm, this.#bgmVolume);
        for (const handle of this.#pendingBgm) {
          setAudioVolume(handle, this.#bgmVolume);
        }
        return 1;
      case "setSoundVolume":
        this.#soundVolume = volume(value);
        for (const handle of this.#soundSlots)
          if (handle) setAudioVolume(handle, this.#soundVolume);
        for (const handle of this.#pendingSounds) {
          setAudioVolume(handle, this.#soundVolume);
        }
        return 1;
    }
  }

  graphicsReadPixels(id: number, x: number, y: number, size: 32 | 256 = 256): GraphicsReadCache | null {
    const buffer = this.#graphics.get(id);
    if (!buffer || x < 0 || y < 0 || x >= buffer.width || y >= buffer.height) return null;
    this.materializeGraphics(buffer);
    const left = Math.floor(x / size) * size;
    const top = Math.floor(y / size) * size;
    const width = Math.min(size, buffer.width - left);
    const height = Math.min(size, buffer.height - top);
    const data = buffer.context.getImageData(left, top, width, height).data;
    return { id, x: left, y: top, width, height, data: data.buffer as ArrayBuffer };
  }

  async graphics(
    command: GraphicsCommand,
    arguments_: readonly RuntimeValue[],
    signal?: AbortSignal,
    spriteIdentity?: number,
    selectedSpriteIdentity?: number,
  ): Promise<number | string | readonly number[]> {
    signal?.throwIfAborted();
    if (command.startsWith("cbg")) {
      return this.clientBackground(
        command,
        arguments_,
        signal,
        spriteIdentity,
        selectedSpriteIdentity,
      );
    }
    const args = arguments_.map(integerValue);
    const id = args[0] ?? -1;
    graphicsId(id);
    const buffer = this.#graphics.get(id);
    switch (command) {
      case "create": {
        const width = args[1] ?? 0;
        const height = args[2] ?? 0;
        if (this.#graphics.has(id)) return 0;
        if (!graphicsDimensionsAllowed(width, height))
          throw new Error(`GCREATE dimensions out of range: ${width}×${height}`);
        if (!this.canAllocateGraphics(width, height))
          throw new Error("GCREATE exceeds graphics memory budget");
        const canvas = new OffscreenCanvas(width, height);
        const context = canvas.getContext("2d", { willReadFrequently: true });
        if (!context) return 0;
        this.#graphics.set(id, {
          canvas,
          context,
          sourceBitmap: null,
          revision: 0,
          width,
          height,
          active: true,
          brush: null,
          pen: null,
          penWidth: 0,
          dashStyle: 0,
          dashCap: "butt",
          font: null,
        });
        this.invalidateGraphicsCreation(id);
        return 1;
      }
      case "createFromFile":
        if (buffer) return 0;
        return this.createGraphicsFromFile(
          id,
          stringValue(arguments_[1]),
          integerValue(arguments_[2]) !== 0,
          signal,
        );
      case "load":
        if (buffer) return 0;
        return this.loadGraphics(
          id,
          args[1] ?? -1,
          stringValue(arguments_[2]),
          signal,
        );
      case "save":
        if (!buffer) return 0;
        this.materializeGraphics(buffer);
        return this.saveGraphics(
          buffer,
          args[1] ?? -1,
          stringValue(arguments_[2]),
          signal,
        );
      case "created":
        return Number(buffer !== undefined);
      case "dispose":
        if (!buffer) return 0;
        buffer.active = false;
        buffer.sourceBitmap?.close();
        buffer.sourceBitmap = null;
        this.#graphics.delete(id);
        this.invalidateGraphicsImages(id);
        const resetSelection = this.#cbgButtonMap === id;
        this.#cbgInvalidator?.(resetSelection);
        return 1;
      case "clear": {
        colorArgb(args[1] ?? -1);
        if (!buffer) return 0;
        this.materializeGraphics(buffer);
        const [x, y, width, height] =
          args.length === 6
            ? rectangle(args, 2)
            : [0, 0, buffer.canvas.width, buffer.canvas.height];
        buffer.context.save();
        try {
          if (args.length === 6) {
            buffer.context.beginPath();
            buffer.context.rect(x, y, width, height);
            buffer.context.clip();
          }
          buffer.context.resetTransform();
          buffer.context.clearRect(0, 0, buffer.width, buffer.height);
          buffer.context.fillStyle = argb(args[1] ?? 0);
          buffer.context.fillRect(0, 0, buffer.width, buffer.height);
        } finally {
          buffer.context.restore();
        }
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      }
      case "setBrush":
        if (!buffer) return 0;
        buffer.brush = colorArgb(args[1] ?? -1);
        return 1;
      case "fillRectangle":
        if (!buffer) return 0;
        this.materializeGraphics(buffer);
        {
          const [x, y, width, height] = rectangle(args, 1);
          const color = buffer.brush ?? colorArgb(args[5] ?? -1);
          buffer.context.save();
          buffer.context.fillStyle = argb(color);
          buffer.context.fillRect(x, y, width, height);
          buffer.context.restore();
        }
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      case "setPen":
        if (!buffer) return 0;
        {
          const color = colorArgb(args[1] ?? -1);
          const width = args[2] ?? 0;
          if (width < 0)
            throw new Error(`GSETPEN width out of range: ${width}`);
          buffer.pen = color;
          buffer.penWidth = width;
        }
        return 1;
      case "setDashStyle":
        if (!buffer) return 0;
        {
          const style = args[1] ?? -1;
          const cap = args[2] ?? -1;
          if (style < 0 || style > 4)
            throw new Error(`GDASHSTYLE style out of range: ${style}`);
          if (cap !== 0 && cap !== 2 && cap !== 3) {
            throw new Error(`GDASHSTYLE cap out of range: ${cap}`);
          }
          if (buffer.pen === null) {
            buffer.pen = colorArgb(args[3] ?? 0xff00_0000);
            buffer.penWidth = 1;
          }
          buffer.dashStyle = style;
          buffer.dashCap = cap === 3 ? "triangle" : cap === 2 ? "round" : "butt";
        }
        return 1;
      case "drawLine":
        if (!buffer) return 0;
        this.materializeGraphics(buffer);
        point(args, 1);
        point(args, 3);
        const width = buffer.pen === null ? 1 : buffer.penWidth;
        buffer.context.save();
        try {
          const color = buffer.pen ?? colorArgb(args[5] ?? -1);
          if (buffer.dashCap === "triangle") {
            drawTriangleCappedLine(
              buffer.context,
              args[1] ?? 0,
              args[2] ?? 0,
              args[3] ?? 0,
              args[4] ?? 0,
              color,
              width,
              buffer.dashStyle,
            );
          } else {
            buffer.context.strokeStyle = argb(color);
            buffer.context.lineWidth = width;
            buffer.context.setLineDash(dashPattern(buffer.dashStyle, width));
            buffer.context.lineCap =
              buffer.dashStyle === 0 ? "butt" : buffer.dashCap;
            buffer.context.beginPath();
            buffer.context.moveTo(args[1] ?? 0, args[2] ?? 0);
            buffer.context.lineTo(args[3] ?? 0, args[4] ?? 0);
            buffer.context.stroke();
          }
        } finally {
          buffer.context.restore();
        }
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      case "drawGraphics": {
        if (!buffer) return 0;
        const sourceId = args[1] ?? -1;
        graphicsId(sourceId);
        const source = this.#graphics.get(sourceId);
        if (!source) return 0;
        this.materializeGraphics(buffer);
        this.materializeGraphics(source);
        const [destX, destY, destWidth, destHeight] = rectangle(args, 2);
        const [sourceX, sourceY, sourceWidth, sourceHeight] = rectangle(
          args,
          6,
        );
        if (args.length === 35 && !(
          sourceX === 0 && sourceY === 0 &&
          sourceWidth === source.canvas.width && sourceHeight === source.canvas.height &&
          destWidth > 0 && destHeight > 0 && isIdentityColorMatrix(args.slice(10))
        )) {
          const destinationRevision = buffer.revision;
          const sourceRevision = source.revision;
          const epoch = this.#lifecycleEpoch;
          const transformed = await transformedGraphicsRegion(
            source.canvas,
            sourceX,
            sourceY,
            sourceWidth,
            sourceHeight,
            args.slice(10),
            () => epoch === this.#lifecycleEpoch && buffer.active && source.active &&
              buffer.revision === destinationRevision && source.revision === sourceRevision,
            signal,
          );
          if (!transformed) return 0;
          if (transformed.kind === "empty") return 1;
          const [drawX, drawY, drawWidth, drawHeight] = transformedDestination(
            transformed,
            destX,
            destY,
            destWidth,
            destHeight,
          );
          buffer.context.drawImage(
            transformed.canvas,
            0,
            0,
            transformed.canvas.width,
            transformed.canvas.height,
            drawX,
            drawY,
            drawWidth,
            drawHeight,
          );
          this.invalidateGraphicsImages(id);
          this.#cbgInvalidator?.();
          return 1;
        }
        buffer.context.drawImage(
          source.canvas,
          sourceX,
          sourceY,
          sourceWidth,
          sourceHeight,
          destX,
          destY,
          destWidth,
          destHeight,
        );
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      }
      case "drawGraphicsMasked": {
        if (!buffer) return 0;
        const sourceId = args[1] ?? -1;
        graphicsId(sourceId);
        const source = this.#graphics.get(sourceId);
        if (!source) return 0;
        const maskId = args[2] ?? -1;
        graphicsId(maskId);
        const mask = this.#graphics.get(maskId);
        if (!mask) return 0;
        this.materializeGraphics(buffer);
        this.materializeGraphics(source);
        this.materializeGraphics(mask);
        if (
          source.canvas.width !== mask.canvas.width ||
          source.canvas.height !== mask.canvas.height
        ) {
          return 0;
        }
        const [x, y] = point(args, 3);
        if (
          x < 0 ||
          y < 0 ||
          x + source.canvas.width > buffer.canvas.width ||
          y + source.canvas.height > buffer.canvas.height
        ) {
          return 0;
        }
        const width = source.canvas.width;
        const height = source.canvas.height;
        if (width * height <= 262_144) {
          const sourcePixels = source.context.getImageData(0, 0, width, height).data;
          const maskPixels = mask.context.getImageData(0, 0, width, height).data;
          const destination = buffer.context.getImageData(x, y, width, height);
          blendBlueMask(destination.data, sourcePixels, maskPixels);
          buffer.context.putImageData(destination, x, y);
          this.invalidateGraphicsImages(id);
          this.#cbgInvalidator?.();
          return 1;
        }
        const destinationRevision = buffer.revision;
        const sourceRevision = source.revision;
        const maskRevision = mask.revision;
        const epoch = this.#lifecycleEpoch;
        const destination = new ImageData(width, height);
        const rows = Math.max(1, Math.floor(131_072 / width));
        for (let top = 0; top < height; top += rows) {
          const count = Math.min(rows, height - top);
          const sourcePixels = source.context.getImageData(0, top, width, count).data;
          const maskPixels = mask.context.getImageData(0, top, width, count).data;
          const pixels = buffer.context.getImageData(x, y + top, width, count).data;
          blendBlueMask(pixels, sourcePixels, maskPixels);
          destination.data.set(pixels, top * width * 4);
          await yieldGraphics(signal);
          if (epoch !== this.#lifecycleEpoch || !buffer.active || !source.active || !mask.active ||
              buffer.revision !== destinationRevision || source.revision !== sourceRevision || mask.revision !== maskRevision) return 0;
        }
        buffer.context.putImageData(destination, x, y);
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      }
      case "drawGraphicsRotated": {
        if (!buffer) return 0;
        const sourceId = args[1] ?? -1;
        graphicsId(sourceId);
        const source = this.#graphics.get(sourceId);
        if (!source) return 0;
        this.materializeGraphics(buffer);
        this.materializeGraphics(source);
        const angle = args[2] ?? 0;
        const [pivotX, pivotY] =
          args.length === 5
            ? point(args, 3)
            : [
                Math.trunc(source.canvas.width / 2),
                Math.trunc(source.canvas.height / 2),
              ];
        const transform = buffer.context.getTransform();
        buffer.context.setTransform(1, 0, 0, 1, 0, 0);
        buffer.context.translate(pivotX, pivotY);
        buffer.context.rotate((Math.fround(angle) * Math.PI) / 180);
        buffer.context.translate(-pivotX, -pivotY);
        buffer.context.transform(transform.a, transform.b, transform.c, transform.d, transform.e, transform.f);
        buffer.context.drawImage(source.canvas, 0, 0);
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      }
      case "drawSprite":
        if (!buffer) return 0;
        this.materializeGraphics(buffer);
        {
          const epoch = this.#lifecycleEpoch;
          const revision = buffer.revision;
          const current = () =>
            !signal?.aborted &&
            epoch === this.#lifecycleEpoch &&
            buffer.active &&
            revision === buffer.revision &&
            this.#graphics.get(id) === buffer;
          let result: number;
          try {
            result = await this.drawSprite(buffer, arguments_, current, signal, spriteIdentity);
          } catch (error) {
            if (!signal?.aborted && this.#disposeController.signal.aborted) {
              return 0;
            }
            throw error;
          }
          if (result) {
            this.invalidateGraphicsImages(id);
            this.#cbgInvalidator?.();
          }
          return result;
        }
      case "setFont": {
        if (!buffer) return 0;
        const name = stringValue(arguments_[1]);
        const size = graphicsFontSize(args[2] ?? 0);
        const style = graphicsFontStyle(integerBitmaskValue(arguments_[3]));
        if (!this.fontAvailable(name)) return 0;
        buffer.font = { name, size, style };
        return 1;
      }
      case "drawText": {
        if (!buffer) return [0];
        this.materializeGraphics(buffer);
        const text = stringValue(arguments_[1]);
        const [x, y] = point(args, 2);
        const font = buffer.font ?? {
          name: stringValue(arguments_[5]),
          size: 100,
          style: graphicsFontStyle(args[6] ?? 0),
        };
        const defaultColor = colorArgb(args[4] ?? -1);
        const metrics = drawGraphicsText(
          buffer,
          text,
          x,
          y,
          font,
          defaultColor,
        );
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return [1, metrics.width, metrics.height];
      }
      case "getFont":
        if (!buffer) return "";
        if (!buffer.font) throw new Error("GGETFONT requires GSETFONT");
        return buffer.font.name;
      case "getFontSize":
        if (!buffer) return 0;
        if (!buffer.font) throw new Error("GGETFONTSIZE requires GSETFONT");
        return buffer.font.size;
      case "getFontStyle":
        if (!buffer) return 0;
        if (!buffer.font) throw new Error("GGETFONTSTYLE requires GSETFONT");
        return buffer.font.style;
      case "getTextSize": {
        const text = stringValue(arguments_[0]);
        const font = {
          name: stringValue(arguments_[1]),
          size: graphicsFontSize(args[2] ?? 0),
          style: graphicsFontStyle(integerBitmaskValue(arguments_[3])),
        };
        if (!this.fontAvailable(font.name))
          return [0, 0];
        const metrics = measureGraphicsText(
          new OffscreenCanvas(1, 1),
          text,
          font,
        );
        return [metrics.width, metrics.height];
      }
      case "getColor": {
        if (!buffer) return -1;
        this.materializeGraphics(buffer);
        const x = args[1] ?? -1;
        const y = args[2] ?? -1;
        point(args, 1);
        if (
          x < 0 ||
          y < 0 ||
          x >= buffer.canvas.width ||
          y >= buffer.canvas.height
        )
          return -1;
        const [red = 0, green = 0, blue = 0, alpha = 0] =
          buffer.context.getImageData(x, y, 1, 1).data;
        return (alpha * 0x1000000 + red * 0x10000 + green * 0x100 + blue) >>> 0;
      }
      case "getWidth":
        return buffer?.width ?? 0;
      case "getHeight":
        return buffer?.height ?? 0;
      case "getBrush":
        if (!buffer) return 0;
        if (buffer.brush === null)
          throw new Error("GGETBRUSH requires GSETBRUSH");
        return buffer.brush >>> 0;
      case "getPen":
        if (!buffer) return 0;
        if (buffer.pen === null) throw new Error("GGETPEN requires GSETPEN");
        return buffer.pen >>> 0;
      case "getPenWidth":
        if (!buffer) return 0;
        if (buffer.pen === null)
          throw new Error("GGETPENWIDTH requires GSETPEN");
        return buffer.penWidth;
      case "setColor": {
        if (!buffer) return 0;
        const color = colorArgb(args[1] ?? -1);
        const x = args[2] ?? -1;
        const y = args[3] ?? -1;
        point(args, 2);
        this.materializeGraphics(buffer);
        if (
          x < 0 ||
          y < 0 ||
          x >= buffer.canvas.width ||
          y >= buffer.canvas.height
        )
          return 0;
        const pixel = buffer.context.getImageData(x, y, 1, 1);
        pixel.data[0] = (color >>> 16) & 0xff;
        pixel.data[1] = (color >>> 8) & 0xff;
        pixel.data[2] = color & 0xff;
        pixel.data[3] = color >>> 24;
        buffer.context.putImageData(pixel, x, y);
        this.invalidateGraphicsImages(id);
        this.#cbgInvalidator?.();
        return 1;
      }
      case "spriteCreate":
        return this.createGraphicsSprite(arguments_);
      case "spriteDispose":
        return this.disposeSprite(stringValue(arguments_[0]));
      case "spriteDisposeAll":
        return this.disposeAllSprites(integerValue(arguments_[0]) !== 0);
      case "spriteSetPosition":
        return this.positionSprite(
          stringValue(arguments_[0]),
          integerValue(arguments_[1]),
          integerValue(arguments_[2]),
          false,
          spriteIdentity,
          signal,
        );
      case "spriteMove":
        return this.positionSprite(
          stringValue(arguments_[0]),
          integerValue(arguments_[1]),
          integerValue(arguments_[2]),
          true,
          spriteIdentity,
          signal,
        );
      case "spriteAnimeCreate":
        return this.createAnimeSprite(arguments_);
      case "spriteAnimeAddFrame":
        return this.addAnimeFrame(arguments_, spriteIdentity);
      case "spriteGetColor":
        return this.spriteColor(
          stringValue(arguments_[0]),
          integerValue(arguments_[1]),
          integerValue(arguments_[2]),
          spriteIdentity,
          signal,
        );
      case "cbgClear":
      case "cbgClearButton":
      case "cbgRemoveButtonMap":
      case "cbgRemoveRange":
      case "cbgSetButtonMap":
      case "cbgSetButtonSprite":
      case "cbgSetGraphics":
      case "cbgSetSprite":
        throw new Error("unreachable CBG dispatch");
    }
  }

  setClientBackgroundInvalidator(
    invalidator: ((resetSelection?: boolean) => void) | null,
  ): void {
    this.#cbgInvalidator = invalidator;
  }

  setImageInvalidator(invalidator: (() => void) | null): void {
    this.#imageInvalidator = invalidator;
  }

  async renderClientBackground(
    back: CanvasRenderingContext2D,
    front: CanvasRenderingContext2D,
    width: number,
    height: number,
    selectedButton: number,
    current: () => boolean = () => true,
    signal?: AbortSignal,
    frame?: { readonly width: number; readonly height: number; readonly scale: number },
    committed?: () => void,
  ): Promise<number | null> {
    const epoch = this.#lifecycleEpoch;
    const sourceGeneration = this.#spriteSourceGeneration;
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    const active = (): boolean => !linked.signal.aborted && epoch === this.#lifecycleEpoch && sourceGeneration === this.#spriteSourceGeneration && current();
    const previous = this.#cbgRenderTail;
    let release!: () => void;
    const done = new Promise<void>((resolve) => { release = resolve; });
    this.#cbgRenderTail = previous.then(() => done);
    let backCanvas: OffscreenCanvas | null = null;
    let frontCanvas: OffscreenCanvas | null = null;
    try {
      await abortableHostWait(previous, linked.signal);
      if (!active()) return null;
      const sameCanvas = back.canvas === front.canvas;
      backCanvas = new OffscreenCanvas(frame?.width ?? back.canvas.width, frame?.height ?? back.canvas.height);
      frontCanvas = sameCanvas ? backCanvas : new OffscreenCanvas(frame?.width ?? front.canvas.width, frame?.height ?? front.canvas.height);
      const backStage = backCanvas.getContext("2d");
      const frontStage = sameCanvas ? backStage : frontCanvas.getContext("2d");
      if (!backStage || !frontStage) throw new Error("client background staging context is unavailable");
      if (frame) {
        backStage.setTransform(frame.scale, 0, 0, frame.scale, 0, 0);
        if (!sameCanvas) frontStage.setTransform(frame.scale, 0, 0, frame.scale, 0, 0);
      } else {
        backStage.setTransform(back.getTransform());
        if (!sameCanvas) frontStage.setTransform(front.getTransform());
      }
      let nextFrame: number | null = null;
      for (const layer of this.#cbgLayers) {
        if (!active()) return null;
        const context = layer.z > 0 ? backStage : frontStage;
        if (layer.kind === "graphics") {
          const buffer = this.#graphics.get(layer.id);
          if (!buffer?.active) continue;
          this.materializeGraphics(buffer);
          context.drawImage(buffer.canvas, 0, 0, layer.width, layer.height, layer.x, layer.y + height - layer.height, layer.width, layer.height);
          continue;
        }
        const sprite = layer.kind === "button" && layer.button === selectedButton ? layer.selected : layer.normal;
        if (!sprite) continue;
        const deadline = await this.drawClientBackgroundSprite(context, sprite, layer.x, layer.y, height, active, linked.signal);
        if (!active()) return null;
        if (deadline === -1) return -1;
        if (deadline !== null) {
          nextFrame = Math.min(nextFrame ?? deadline, deadline);
        }
      }
      if (!active()) return null;
      commitClientBackground(back, backCanvas, width, height, frame);
      if (!sameCanvas) commitClientBackground(front, frontCanvas, width, height, frame);
      committed?.();
      return nextFrame === null ? null : Math.max(1, nextFrame - performance.now());
    } catch (error) {
      if (this.#disposeController.signal.aborted && !signal?.aborted) return null;
      if (error instanceof ImageMapSourceUnavailable && active()) return 1000;
      throw error;
    } finally {
      if (backCanvas) { backCanvas.width = 1; backCanvas.height = 1; }
      if (frontCanvas && frontCanvas !== backCanvas) { frontCanvas.width = 1; frontCanvas.height = 1; }
      release();
      linked.cleanup();
    }
  }

  async renderClientBackgroundPlanes(
    boundaries: readonly number[],
    height: number,
    selectedButton: number,
    current: () => boolean,
    signal: AbortSignal,
    frame: { readonly width: number; readonly height: number; readonly scale: number },
    retainedPixels: number,
    publish: (planes: readonly { depth: number; canvas: OffscreenCanvas; x: number; y: number }[]) => void,
  ): Promise<number | null> {
    const epoch = this.#lifecycleEpoch;
    const sourceGeneration = this.#spriteSourceGeneration;
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    const active = (): boolean => !linked.signal.aborted && epoch === this.#lifecycleEpoch && sourceGeneration === this.#spriteSourceGeneration && current();
    const previous = this.#cbgRenderTail;
    let release!: () => void;
    const done = new Promise<void>((resolve) => { release = resolve; });
    this.#cbgRenderTail = previous.then(() => done);
    const planes: { depth: number; canvas: OffscreenCanvas; x: number; y: number }[] = [];
    try {
      await abortableHostWait(previous, linked.signal);
      if (!active()) return null;
      const groups = new Map<number, { depth: number; left: number; top: number; right: number; bottom: number; layers: ClientBackgroundLayer[] }>();
      for (const layer of this.#cbgLayers) {
        if (!active()) return null;
        const sprite = layer.kind === "graphics" ? null : layer.kind === "button" && layer.button === selectedButton ? layer.selected : layer.normal;
        if (layer.kind !== "graphics" && !sprite) continue;
        if (layer.kind === "graphics" && !this.#graphics.get(layer.id)?.active) continue;
        const layerWidth = layer.kind === "graphics" ? layer.width : sprite!.width;
        const layerHeight = layer.kind === "graphics" ? layer.height : sprite!.height;
        let minX = sprite ? Math.min(0, sprite.x) : 0;
        let minY = sprite ? Math.min(0, sprite.y) : 0;
        let maxX = Math.max(layerWidth, (sprite?.x ?? 0) + layerWidth);
        let maxY = Math.max(layerHeight, (sprite?.y ?? 0) + layerHeight);
        if (sprite && "frames" in sprite) {
          for (const image of sprite.frames) {
            const imageWidth = "cropWidth" in image ? Math.abs(image.cropWidth) : image.width;
            const imageHeight = "cropHeight" in image ? Math.abs(image.cropHeight) : image.height;
            minX = Math.min(minX, sprite.x + image.x);
            minY = Math.min(minY, sprite.y + image.y);
            maxX = Math.max(maxX, sprite.x + image.x + imageWidth);
            maxY = Math.max(maxY, sprite.y + image.y + imageHeight);
          }
        }
        const baseY = layer.y + height - layerHeight;
        const left = Math.max(0, Math.floor((layer.x + minX) * frame.scale));
        const top = Math.max(0, Math.floor((baseY + minY) * frame.scale));
        const right = Math.min(frame.width, Math.ceil((layer.x + maxX) * frame.scale));
        const bottom = Math.min(frame.height, Math.ceil((baseY + maxY) * frame.scale));
        if (left >= right || top >= bottom) continue;
        const boundary = boundaries.findIndex((depth) => layer.z >= depth);
        const key = boundary < 0 ? boundaries.length : boundary;
        const group = groups.get(key);
        if (group) {
          group.left = Math.min(group.left, left);
          group.top = Math.min(group.top, top);
          group.right = Math.max(group.right, right);
          group.bottom = Math.max(group.bottom, bottom);
          group.layers.push(layer);
        } else {
          groups.set(key, { depth: layer.z, left, top, right, bottom, layers: [layer] });
        }
      }
      const pixels = [...groups.values()].reduce((sum, group) => sum + (group.right - group.left) * (group.bottom - group.top), 0);
      if (retainedPixels + pixels * 2 > MAX_CLIENT_BACKGROUND_PLANE_PIXELS) {
        throw new ClientBackgroundPlaneBudgetError();
      }
      let nextFrame: number | null = null;
      for (const group of groups.values()) {
        const canvas = new OffscreenCanvas(group.right - group.left, group.bottom - group.top);
        const context = canvas.getContext("2d");
        if (!context) {
          canvas.width = 1;
          canvas.height = 1;
          throw new Error("client background staging context is unavailable");
        }
        planes.push({ depth: group.depth, canvas, x: group.left / frame.scale, y: group.top / frame.scale });
        context.setTransform(frame.scale, 0, 0, frame.scale, -group.left, -group.top);
        for (const layer of group.layers) {
          if (!active()) return null;
          if (layer.kind === "graphics") {
            const buffer = this.#graphics.get(layer.id);
            if (!buffer?.active) continue;
            this.materializeGraphics(buffer);
            context.drawImage(buffer.canvas, 0, 0, layer.width, layer.height, layer.x, layer.y + height - layer.height, layer.width, layer.height);
            continue;
          }
          const sprite = layer.kind === "button" && layer.button === selectedButton ? layer.selected : layer.normal;
          if (!sprite) continue;
          const deadline = await this.drawClientBackgroundSprite(context, sprite, layer.x, layer.y, height, active, linked.signal);
          if (!active()) return null;
          if (deadline === -1) return -1;
          if (deadline !== null) {
            nextFrame = Math.min(nextFrame ?? deadline, deadline);
          }
        }
      }
      if (!active()) return null;
      publish(planes);
      return nextFrame === null ? null : Math.max(1, nextFrame - performance.now());
    } catch (error) {
      if (this.#disposeController.signal.aborted && !signal.aborted) return null;
      if (error instanceof ImageMapSourceUnavailable && active()) return 1000;
      throw error;
    } finally {
      for (const { canvas } of planes) { canvas.width = 1; canvas.height = 1; }
      release();
      linked.cleanup();
    }
  }

  clientBackgroundButtonAt(x: number, y: number, clientHeight: number): number {
    const map = this.#cbgButtonMap === null
      ? undefined
      : this.#graphics.get(this.#cbgButtonMap);
    if (!map?.active) return -1;
    this.materializeGraphics(map);
    const mapY = y - clientHeight + map.canvas.height;
    if (x < 0 || mapY < 0 || x >= map.canvas.width || mapY >= map.canvas.height)
      return -1;
    const [red = 0, green = 0, blue = 0, alpha = 0] = map.context.getImageData(
      Math.trunc(x),
      Math.trunc(mapY),
      1,
      1,
    ).data;
    return alpha === 255 ? red * 0x10000 + green * 0x100 + blue : -1;
  }

  clientBackgroundTooltip(button: number): string {
    if (button < 0) return "";
    for (const layer of this.#cbgLayers) {
      if (layer.kind === "button" && layer.button === button && layer.tooltip) {
        return layer.tooltip;
      }
    }
    return "";
  }

  hasClientBackgroundBehind(): boolean {
    return this.#cbgLayers.some(
      (layer) =>
        layer.z > 0 &&
        (layer.kind !== "graphics" || this.#graphics.get(layer.id)?.active === true),
    );
  }

  hasClientBackground(): boolean {
    return this.#cbgLayers.some(
      (layer) =>
        layer.kind !== "graphics" || this.#graphics.get(layer.id)?.active === true,
    );
  }

  async spriteCreated(name: string): Promise<boolean> {
    const key = spriteKey(name);
    if (!key) return false;
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) return this.dynamicSpriteCreated(dynamic);
    if (this.#disposedStaticSprites.has(key)) return false;
    return this.spriteNameDeclared(key);
  }

  syncSpriteReferences(generations: readonly number[]): void {
    this.#retainedSpriteGenerations.clear();
    for (const generation of generations) {
      if (Number.isSafeInteger(generation) && generation > 0) {
        this.#retainedSpriteGenerations.add(generation);
      }
    }
    for (const [generation, retired] of this.#retiredSprites) {
      if (!this.#retainedSpriteGenerations.has(retired.generation)) {
        this.#retiredSprites.delete(generation);
      }
    }
  }

  async spriteIdentity(
    name: string,
    animationOnly = false,
  ): Promise<{ created: boolean; generation: number } | null> {
    const key = spriteKey(name);
    if (!key) return null;
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      if (animationOnly && dynamic.kind !== "anime") {
        throw new Error("SPRITEANIMEADDFRAME requires an animated sprite");
      }
      return {
        created: this.dynamicSpriteCreated(dynamic),
        generation: dynamic.generation,
      };
    }
    if (this.#disposedStaticSprites.has(key)) {
      return { created: false, generation: 0 };
    }
    const sprite = await this.resolveSprite(key);
    if (!sprite) return { created: false, generation: 0 };
    if (animationOnly && !("frames" in sprite)) {
      throw new Error("SPRITEANIMEADDFRAME requires an animated sprite");
    }
    return { created: true, generation: this.spriteGeneration(key) };
  }

  private async drawSprite(
    destination: GraphicsBuffer,
    arguments_: readonly RuntimeValue[],
    current: () => boolean = () => true,
    signal?: AbortSignal,
    spriteIdentity?: number,
  ): Promise<number> {
    signal?.throwIfAborted();
    if (!current()) return 0;
    const key = spriteKey(stringValue(arguments_[1]));
    if (!key) return 0;
    const matrix =
      arguments_.length === 31
        ? arguments_.slice(6).map(integerValue)
        : undefined;
    const retiredCapture = this.retiredSprite(key, spriteIdentity);
    if (retiredCapture) {
      if (!isDynamicSprite(retiredCapture) && "frames" in retiredCapture) return 0;
      if (!isDynamicSprite(retiredCapture) || retiredCapture.kind !== "anime") {
        throw new Error("GDRAWSPRITE captured a disposed sprite");
      }
      const retired = retiredCapture;
      const rect = spriteDestination(arguments_, retired.width, retired.height);
      if (!rect) return 0;
      const { x, y } = retired;
      const spriteCurrent = () => current() && this.retiredSprite(key, spriteIdentity) === retired && retired.x === x && retired.y === y;
      return Number(await this.drawDynamicSprite(destination.context, retired, rect, matrix, false, spriteCurrent, signal));
    }
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      if (!this.spriteIdentityMatches(key, spriteIdentity)) return 0;
      if (!current()) return 0;
      if (!this.dynamicSpriteCreated(dynamic)) {
        if (spriteIdentity !== undefined) {
          throw new Error("GDRAWSPRITE captured a disposed sprite");
        }
        return 0;
      }
      const rect = spriteDestination(arguments_, dynamic.width, dynamic.height);
      if (!rect) return 0;
      const { x, y } = dynamic;
      const spriteCurrent = () => current() && this.#dynamicSprites.get(key) === dynamic && dynamic.x === x && dynamic.y === y;
      return Number(await this.drawDynamicSprite(destination.context, dynamic, rect, matrix, false, spriteCurrent, signal));
    }
    if (!this.spriteIdentityMatches(key, spriteIdentity)) return 0;
    if (this.#disposedStaticSprites.has(key)) return 0;
    const sprite = await this.resolveSprite(key, signal);
    if (!sprite || !current()) return 0;
    const rect = spriteDestination(arguments_, sprite.width, sprite.height);
    if (!rect) return 0;
    const { x, y } = sprite;
    const sourceGeneration = this.#spriteSourceGeneration;
    const spriteCurrent = () => current() && sourceGeneration === this.#spriteSourceGeneration &&
      !this.#disposedStaticSprites.has(key) && this.spriteIdentityMatches(key, spriteIdentity) && sprite.x === x && sprite.y === y;
    await this.drawStaticSprite(destination.context, sprite, rect, matrix, spriteCurrent, signal);
    return Number(spriteCurrent());
  }

  private async drawDynamicSprite(
    context: GraphicsContext,
    sprite: DynamicSprite,
    rect: readonly [number, number, number, number],
    matrix?: readonly number[],
    pointMode = false,
    current: () => boolean = () => true,
    signal?: AbortSignal,
    onDeadline?: (deadline: number | null) => void,
  ): Promise<boolean> {
    if (sprite.kind === "graphics") {
      const source = this.#graphics.get(sprite.graphicsId);
      if (!source) return true;
      this.materializeGraphics(source);
      const revision = source.revision;
      await drawSpriteRegion(
        context,
        source.canvas,
        sprite.cropX,
        sprite.cropY,
        sprite.cropWidth,
        sprite.cropHeight,
        sprite.x,
        sprite.y,
        sprite.width,
        sprite.height,
        rect,
        matrix,
        sprite.x === 0 && sprite.y === 0,
        pointMode ? "single" : undefined,
        undefined,
        () => current() && source.active && source.revision === revision,
        signal,
      );
      return current() && source.active && source.revision === revision;
    }
    const now = performance.now();
    const state = animationState(sprite, now);
    onDeadline?.(state ? now + state.remaining : null);
    const frame = state ? sprite.frames[state.index] : null;
    if (!frame || frame.width <= 0 || frame.height <= 0) return true;
    const source = this.#graphics.get(frame.graphicsId);
    if (!source) return true;
    this.materializeGraphics(source);
    const revision = source.revision;
    await drawSpriteRegion(
      context,
      source.canvas,
      frame.cropX,
      frame.cropY,
      frame.width,
      frame.height,
      sprite.x + frame.x,
      sprite.y + frame.y,
      sprite.width,
      sprite.height,
      rect,
      matrix,
      false,
      pointMode ? "anime" : undefined,
      undefined,
      () => current() && source.active && source.revision === revision,
      signal,
    );
    return current() && source.active && source.revision === revision;
  }

  private async drawStaticSprite(
    context: GraphicsContext,
    sprite: SpriteMetadata,
    rect: readonly [number, number, number, number],
    matrix?: readonly number[],
    current: () => boolean = () => true,
    signal?: AbortSignal,
  ): Promise<void> {
    const frame = "frames" in sprite ? currentFrame(sprite) : sprite;
    this.rememberSpriteAnimationStart(sprite);
    if (!frame || frame.empty || frame.cropWidth <= 0 || frame.cropHeight <= 0) return;
    const offsetX = "frames" in sprite ? sprite.x + frame.x : frame.x;
    const offsetY = "frames" in sprite ? sprite.y + frame.y : frame.y;
    const captured = await this.captureSpriteSource(frame, signal);
    if (!captured) return;
    const gif = ascii(captured.data, 0, 3) === "GIF";
    const rawMatrix = matrix && [3, 8, 13, 23].some((index) => (matrix[index] ?? 0) !== 0);
    const lease = !("frames" in sprite) && !gif && !rawMatrix
      ? await this.clientBackgroundBitmap(frame, signal, true)
      : null;
    const bitmap = lease?.bitmap ?? await decodeImageBitmapWithSignal(captured.data, frame.path, signal);
    if (!bitmap) {
      lease?.release();
      return;
    }
    try {
      const rawRegion = rawMatrix
        ? await decodeImageArgbRegion(captured.data, frame.cropX, frame.cropY, frame.cropWidth, frame.cropHeight, signal)
        : null;
      if (!current()) return;
      await drawSpriteRegion(
        context, bitmap, lease?.sourceX ?? frame.cropX, lease?.sourceY ?? frame.cropY,
        frame.cropWidth, frame.cropHeight, offsetX, offsetY, sprite.width, sprite.height,
        rect, matrix, !("frames" in sprite) && offsetX === 0 && offsetY === 0, undefined, rawRegion, current, signal,
      );
    } finally {
      if (lease) lease.release();
      else bitmap.close();
    }
  }

  private async drawCachedStaticSprite(
    context: GraphicsContext,
    sprite: SpriteMetadata,
    rect: readonly [number, number, number, number],
    current: () => boolean,
    signal?: AbortSignal,
  ): Promise<number | null> {
    for (let attempt = 0; attempt < 4 && current(); attempt += 1) {
      const now = performance.now();
      const state = "frames" in sprite ? animationState(sprite, now) : null;
      const frame = "frames" in sprite ? state && sprite.frames[state.index] : sprite;
      let deadline = state ? now + state.remaining : null;
      this.rememberSpriteAnimationStart(sprite);
      if (!frame || frame.empty || frame.cropWidth <= 0 || frame.cropHeight <= 0) return deadline;
      const offsetX = "frames" in sprite ? sprite.x + frame.x : frame.x;
      const offsetY = "frames" in sprite ? sprite.y + frame.y : frame.y;
      const lease = await this.clientBackgroundBitmap(frame, signal, false, this.#resourceRenderState);
      if (!lease) return deadline;
      try {
        if (!current()) return -1;
        if ("frames" in sprite) {
          const checkedAt = performance.now();
          const checked = animationState(sprite, checkedAt);
          if (checked && sprite.frames[checked.index] === frame) deadline = checkedAt + checked.remaining;
          else if (attempt < 3) continue;
        }
        await drawSpriteRegion(
          context,
          lease.bitmap,
          lease.sourceX,
          lease.sourceY,
          frame.cropWidth,
          frame.cropHeight,
          offsetX,
          offsetY,
          sprite.width,
          sprite.height,
          rect,
          undefined,
          false,
          "frames" in sprite ? "anime" : "single",
          undefined,
          current,
          signal,
        );
        return deadline;
      } finally {
        lease.release();
      }
    }
    return -1;
  }

  async spriteState(
    name: string,
    property: "width" | "height" | "x" | "y",
  ): Promise<number> {
    const key = spriteKey(name);
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      if (!this.dynamicSpriteCreated(dynamic)) return 0;
      return dynamic[property];
    }
    if (this.#disposedStaticSprites.has(key)) return 0;
    return (await this.resolveSprite(key))?.[property] ?? 0;
  }

  async spriteLayoutDimensions(name: string): Promise<{ width: number; height: number } | null> {
    const key = spriteKey(name);
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) return this.dynamicSpriteCreated(dynamic) ? dynamic : null;
    if (this.#disposedStaticSprites.has(key)) return null;
    return await this.resolveSprite(key);
  }

  async spriteImage(
    name: string,
    signal?: AbortSignal,
  ): Promise<SpriteImage | null> {
    signal?.throwIfAborted();
    const key = spriteKey(name);
    if (!key) return null;
    const ownerSignal = this.#disposeController.signal;
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      return abortableHostWait(this.cachedSpriteImage(
        key,
        this.#dynamicSpriteImages,
        () => this.dynamicSpriteImage(dynamic, key),
      ), signal);
    }
    if (this.#disposedStaticSprites.has(key)) return null;
    if (this.#resourceMutations > 0) {
      return abortableHostWait(this.cachedSpriteImage(
        key,
        this.#resourceMutationSpriteImages,
        () => this.loadSpriteImage(key, ownerSignal, this.#spriteBudget),
      ), signal);
    }
    return abortableHostWait(this.cachedSpriteImage(
      key,
      this.#spriteImages,
      () => this.loadSpriteImage(key, ownerSignal, this.#spriteBudget),
    ), signal);
  }

  private cachedSpriteImage(
    key: string,
    cache: Map<string, Promise<SpriteImage | null>>,
    load: () => Promise<SpriteImage | null>,
  ): Promise<SpriteImage | null> {
    const cached = cache.get(key);
    if (cached) return cached;
    let pending!: Promise<SpriteImage | null>;
    pending = load()
      .then((value) => {
        if (value === null && cache.get(key) === pending) cache.delete(key);
        return value;
      })
      .catch(() => {
        if (cache.get(key) === pending) cache.delete(key);
        return null;
      });
    cache.set(key, pending);
    return pending;
  }

  private cachedSpriteDeclarations(
    signal?: AbortSignal,
  ): Promise<ReadonlyMap<string, readonly SpriteDeclaration[]>> {
    const cached = this.#spriteDeclarations;
    if (cached) return abortableHostWait(cached, signal);
    let pending!: Promise<ReadonlyMap<string, readonly SpriteDeclaration[]>>;
    pending = this.loadSpriteDeclarations(
      this.#disposeController.signal,
    ).catch((error) => {
      if (this.#spriteDeclarations === pending) this.#spriteDeclarations = null;
      throw error;
    });
    this.#spriteDeclarations = pending;
    return abortableHostWait(pending, signal);
  }

  private invalidateGraphicsImages(id: number): void {
    const buffer = this.#graphics.get(id);
    if (buffer) buffer.revision += 1;
    const image = this.#graphicsImages.get(id);
    if (image) {
      this.#graphicsImages.delete(id);
      this.releaseGeneratedImage(image);
    }
    for (const [key, sprite] of this.#dynamicSprites) {
      if (dynamicSpriteUsesGraphics(sprite, id)) {
        this.invalidateDynamicSpriteImage(key, false);
      }
    }
    this.#imageInvalidator?.();
  }

  private invalidateGraphicsCreation(id: number): void {
    this.invalidateGraphicsImages(id);
    this.#cbgInvalidator?.();
  }

  private invalidateDynamicSpriteImage(key: string, notify = true): void {
    const image = this.#dynamicSpriteImages.get(key);
    if (image) {
      this.#dynamicSpriteImages.delete(key);
      this.releaseGeneratedImage(image);
    }
    if (notify) this.#imageInvalidator?.();
  }

  private invalidateDynamicSpriteImages(notify = true): void {
    for (const image of this.#dynamicSpriteImages.values()) {
      this.releaseGeneratedImage(image);
    }
    this.#dynamicSpriteImages.clear();
    if (notify) this.#imageInvalidator?.();
  }

  private releaseGeneratedImage(image: Promise<SpriteImage | null>): void {
    void image
      .then((value) => {
        if (value?.url) this.revokeGeneratedUrl(value.url);
        for (const frame of value?.frames ?? []) {
          this.revokeGeneratedUrl(frame.url);
        }
      })
      .catch(() => undefined);
  }

  private revokeGeneratedUrl(url: string): void {
    if (!this.#generatedSpriteUrls.delete(url)) return;
    URL.revokeObjectURL(url);
  }

  private generatedSpriteUrl(
    blob: Blob,
    width: number,
    height: number,
    budget: SpriteBudget | null = null,
  ): string | null {
    if (
      !graphicsDimensionsAllowed(width, height) ||
      (budget !== null && budget !== this.#spriteBudget && budget !== this.#previousSpriteBudget) ||
      blob.size > MAX_GENERATED_SPRITE_BYTES
    ) {
      return null;
    }
    if (!this.spriteBudgets(budget).every((owner) => {
      let bytes = blob.size;
      for (const value of this.#generatedSpriteUrls.values()) {
        if (value.budget === null || value.budget === owner) bytes += value.bytes;
      }
      return bytes <= MAX_GENERATED_SPRITE_BYTES;
    })) return null;
    const url = URL.createObjectURL(blob);
    this.#generatedSpriteUrls.set(url, { pixels: width * height, bytes: blob.size, budget });
    return url;
  }

  private spriteBudgets(budget: SpriteBudget | null): SpriteBudget[] {
    return budget ? [budget] : [this.#spriteBudget, ...(this.#previousSpriteBudget ? [this.#previousSpriteBudget] : [])];
  }

  private reserveGeneratedSprite(width: number, height: number, budget: SpriteBudget | null = null): boolean {
    if (!graphicsDimensionsAllowed(width, height) || (budget !== null && budget !== this.#spriteBudget && budget !== this.#previousSpriteBudget)) return false;
    if (!this.spriteBudgets(budget).every((owner) => {
      let pixels = width * height;
      let count = 1;
      for (const value of this.#generatedSpriteUrls.values()) {
        if (value.budget === null || value.budget === owner) {
          pixels += value.pixels;
          count += 1;
        }
      }
      for (const [key, value] of this.#spriteReservations) {
        if (key === null || key === owner) {
          pixels += value.pixels;
          count += value.count;
        }
      }
      return pixels <= MAX_GENERATED_SPRITE_PIXELS && count <= MAX_GENERATED_SPRITE_URLS;
    })) return false;
    const reservation = this.#spriteReservations.get(budget) ?? { pixels: 0, count: 0 };
    reservation.pixels += width * height;
    reservation.count += 1;
    this.#spriteReservations.set(budget, reservation);
    return true;
  }

  private releaseGeneratedSpriteReservation(width: number, height: number, budget: SpriteBudget | null = null): void {
    const reservation = this.#spriteReservations.get(budget)!;
    reservation.pixels -= width * height;
    reservation.count -= 1;
    if (!reservation.count) this.#spriteReservations.delete(budget);
  }

  async graphicsImage(name: string): Promise<SpriteImage | null> {
    if (!/^[+-]?\d+$/.test(name.trim())) return null;
    const id = Number(name);
    if (!Number.isSafeInteger(id)) return null;
    const buffer = this.#graphics.get(id);
    if (!buffer) return null;
    let image = this.#graphicsImages.get(id);
    if (!image) {
      let pending!: Promise<SpriteImage | null>;
      pending = this.createGraphicsImage(id, buffer)
        .then((value) => {
          if (value === null && this.#graphicsImages.get(id) === pending) {
            this.#graphicsImages.delete(id);
          }
          return value;
        })
        .catch(() => {
          if (this.#graphicsImages.get(id) === pending) {
            this.#graphicsImages.delete(id);
          }
          return null;
        });
      image = pending;
      this.#graphicsImages.set(id, image);
    }
    return image;
  }

  private async createGraphicsImage(
    id: number,
    buffer: GraphicsBuffer,
  ): Promise<SpriteImage | null> {
    const url = await this.graphicsRegionUrl(
      id,
      0,
      0,
      buffer.width,
      buffer.height,
      buffer.width,
      buffer.height,
      0,
      0,
    );
    return url
      ? {
          url,
          width: buffer.width,
          height: buffer.height,
          x: 0,
          y: 0,
        }
      : null;
  }

  async backgroundImage(
    name: string,
    signal?: AbortSignal,
  ): Promise<BackgroundSpriteImage | null> {
    signal?.throwIfAborted();
    try {
      const key = spriteKey(name);
      if (
        !key ||
        this.#dynamicSprites.has(key) ||
        this.#disposedStaticSprites.has(key)
      )
        return null;
      const metadata = await this.resolveSprite(key, signal);
      if (!metadata || "frames" in metadata) return null;
      const image = await this.spriteImage(key, signal);
      if (!image?.url) return null;
      const baseWidth = metadata.sourceWidth;
      const baseHeight = metadata.sourceHeight;
      const positioned = metadata.x !== 0 || metadata.y !== 0;
      return {
        name: metadata.name,
        url: image.url,
        baseWidth,
        baseHeight,
        x: positioned ? (metadata.x * baseWidth) / metadata.width : 0,
        y: positioned ? (metadata.y * baseHeight) / metadata.height : 0,
        width: positioned
          ? (metadata.cropWidth * baseWidth) / metadata.width
          : baseWidth,
        height: positioned
          ? (metadata.cropHeight * baseHeight) / metadata.height
          : baseHeight,
      };
    } catch {
      signal?.throwIfAborted();
      return null;
    }
  }

  async prepareResourceReload(signal?: AbortSignal, inventory?: ResourceInventory): Promise<ResourceReloadTransaction> {
    if (this.#previousSpriteBudget) throw new Error("resource reload already in progress");
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    const previousEpoch = this.#lifecycleEpoch;
    const previousBudget = this.#spriteBudget;
    const previousSourceGeneration = this.#spriteSourceGeneration;
    const candidateBudget = this.createSpriteBudget();
    const previousBackgroundCache = this.#clientBackgroundCache;
    const candidateBackgroundCache = clientBackgroundCache();
    const previousResourceGeneration = this.#resourceMutationGeneration;
    const previousPaths = this.#files.snapshotResolvedPaths();
    const previousGraphicsBitmaps = new Map(this.#graphicsFileBitmaps);
    const previousGraphicsBitmapPixels = new Map(this.#graphicsFileBitmapPixels);
    let candidateFonts: ProjectFont[] = [];
    const previousSprites = new Map(this.#resolvedSprites);
    const previousPositionOverrides = new Map(
      [...this.#spritePositionOverrides].map(([key, value]) => [
        key,
        { ...value },
      ]),
    );
    const previousAnimationStarts = new Map(this.#spriteAnimationStarts);
    const previousDeclarations = this.#spriteDeclarations;
    const previousDimensions = new Map(this.#spriteDimensions);
    const previousImages = new Map(this.#spriteImages);
    const previousMutationImages = new Map(this.#resourceMutationSpriteImages);
    const previousCbgLayers = [...this.#cbgLayers];
    let refreshedCbgLayers: ClientBackgroundLayer[] = previousCbgLayers;
    let settled = false;
    const releaseBitmaps = (
      bitmaps: Iterable<Promise<ImageBitmap | null>>,
    ): void => {
      for (const bitmap of bitmaps) {
        void bitmap.then(
          (value) => value?.close(),
          () => undefined,
        );
      }
    };
    try {
      linked.signal.throwIfAborted();
    } catch (error) {
      linked.cleanup();
      throw error;
    }
    const verification = inventory && this.#files.verifyResourceReads(inventory);
    this.#lifecycleEpoch += 1;
    this.#spriteBudget = candidateBudget;
    this.#previousSpriteBudget = previousBudget;
    this.#clientBackgroundCache = candidateBackgroundCache;
    this.#retainedClientBackgroundCache = previousBackgroundCache;
    this.#resourceRenderState = { budget: previousBudget, cache: previousBackgroundCache, sourceGeneration: previousSourceGeneration };
    this.#spriteSourceGeneration = this.#nextSpriteSourceGeneration++;
    const epoch = this.#lifecycleEpoch;
    const current = (): boolean =>
      !settled &&
      !signal?.aborted &&
      epoch === this.#lifecycleEpoch &&
      previousResourceGeneration === this.#resourceMutationGeneration &&
      (!verification || verification.current());
    const commit = (): boolean => {
      if (settled) return false;
      if (!current()) {
        rollback();
        return false;
      }
      const fonts = globalThis.document?.fonts;
      const added: FontFace[] = [];
      try {
        if (fonts) for (const font of candidateFonts) {
          for (const { face } of font.faces) {
            fonts.add(face);
            added.push(face);
          }
        }
      } catch (error) {
        for (const face of added) fonts?.delete(face);
        rollback();
        throw error;
      }
      this.clearFonts();
      for (const font of candidateFonts) {
        for (const { face, family } of font.faces) {
          this.#fontFaces.add(face);
          this.#fontFamilies.add(family);
        }
      }
      this.captureSpriteAnimationStarts(previousCbgLayers);
      for (const layer of refreshedCbgLayers) {
        if (layer.kind === "graphics") continue;
        const sprites = layer.kind === "sprite" ? [layer.normal] : [layer.normal, layer.selected];
        for (const sprite of sprites) {
          if (!sprite || !("name" in sprite) || !("frames" in sprite) || sprite.animationStart !== null) continue;
          const start = this.#spriteAnimationStarts.get(spriteKey(sprite.name));
          if (start !== undefined) sprite.animationStart = start;
        }
      }
      settled = true;
      verification?.close();
      this.#resourceRenderState = null;
      if (this.#spriteBudget === candidateBudget) this.#previousSpriteBudget = null;
      previousBudget.maps.clear();
      this.discardClientBackgroundCache(previousBackgroundCache);
      this.#retainedClientBackgroundCache = null;
      releaseBitmaps(previousGraphicsBitmaps.values());
      this.releaseSpriteImages(previousImages.values());
      this.releaseSpriteImages(previousMutationImages.values());
      for (let index = 0; index < previousCbgLayers.length; index += 1) {
        const current = this.#cbgLayers.indexOf(previousCbgLayers[index]!);
        if (current >= 0) this.#cbgLayers[current] = refreshedCbgLayers[index]!;
      }
      this.#cbgInvalidator?.();
      this.#imageInvalidator?.();
      return true;
    };
    const rollback = (): void => {
      if (settled) return;
      settled = true;
      verification?.close();
      this.#resourceRenderState = null;
      candidateBudget.maps.clear();
      if (this.#spriteBudget === candidateBudget) {
        this.#spriteBudget = previousBudget;
        this.#previousSpriteBudget = null;
      }
      if (
        epoch !== this.#lifecycleEpoch ||
        previousResourceGeneration !== this.#resourceMutationGeneration
      ) {
        previousBudget.maps.clear();
        this.discardClientBackgroundCache(previousBackgroundCache);
        this.#retainedClientBackgroundCache = null;
        releaseBitmaps(previousGraphicsBitmaps.values());
        this.releaseSpriteImages(previousImages.values());
        this.releaseSpriteImages(previousMutationImages.values());
        return;
      }
      releaseBitmaps(this.#graphicsFileBitmaps.values());
      this.discardClientBackgroundCache(candidateBackgroundCache);
      this.#spriteSourceGeneration = previousSourceGeneration;
      this.#clientBackgroundCache = previousBackgroundCache;
      this.#retainedClientBackgroundCache = null;
      this.releaseSpriteImages(this.#spriteImages.values());
      this.releaseSpriteImages(this.#resourceMutationSpriteImages.values());
      this.#files.restoreResolvedPaths(previousPaths);
      this.#graphicsFileBitmaps.clear();
      this.#graphicsFileBitmapPixels.clear();
      for (const [key, bitmap] of previousGraphicsBitmaps) {
        this.#graphicsFileBitmaps.set(key, bitmap);
        void bitmap.then(
          (value) => {
            if (
              !value ||
              this.#graphicsFileBitmaps.get(key) !== bitmap ||
              this.#graphicsFileBitmapPixels.has(key)
            ) {
              return;
            }
            if (this.canCacheGraphicsBitmap(key, value.width, value.height)) {
              this.#graphicsFileBitmapPixels.set(key, value.width * value.height);
            } else {
              this.#graphicsFileBitmaps.delete(key);
              value.close();
            }
          },
          () => undefined,
        );
      }
      for (const [key, pixels] of previousGraphicsBitmapPixels) {
        this.#graphicsFileBitmapPixels.set(key, pixels);
      }
      restoreSpriteCache(this.#resolvedSprites, previousSprites);
      this.#spritePositionOverrides.clear();
      for (const [key, position] of previousPositionOverrides) {
        this.#spritePositionOverrides.set(key, { ...position });
      }
      this.#spriteAnimationStarts.clear();
      for (const [key, start] of previousAnimationStarts) {
        this.#spriteAnimationStarts.set(key, start);
      }
      this.#spriteDeclarations = previousDeclarations;
      if (previousDeclarations) void previousDeclarations.catch(() => {
        if (this.#spriteDeclarations === previousDeclarations) this.#spriteDeclarations = null;
      });
      restoreSpriteCache(this.#spriteDimensions, previousDimensions);
      restoreSpriteCache(this.#spriteImages, previousImages);
      restoreSpriteCache(this.#resourceMutationSpriteImages, previousMutationImages);
      this.#lifecycleEpoch = previousEpoch;
      this.#cbgInvalidator?.();
      this.#imageInvalidator?.();
    };
    try {
      this.captureSpriteAnimationStarts(previousCbgLayers);
      this.#files.clearResolvedPaths();
      this.#graphicsFileBitmaps.clear();
      this.#graphicsFileBitmapPixels.clear();
      this.clearSpriteCaches(false);
      this.#resourceMutationSpriteImages.clear();
      candidateFonts = await this.readFonts(linked.signal);
      const declarations = await this.cachedSpriteDeclarations(linked.signal);
      refreshedCbgLayers = await this.refreshClientBackgroundLayers(
        previousCbgLayers,
        linked.signal,
      );
      linked.signal.throwIfAborted();
      if (
        epoch !== this.#lifecycleEpoch ||
        previousResourceGeneration !== this.#resourceMutationGeneration
      ) {
        throw new Error("resource reload was cancelled");
      }
      this.pruneSpriteRuntimeState(declarations);
    } catch (error) {
      rollback();
      linked.cleanup();
      throw error;
    }
    linked.cleanup();
    return { current, commit, rollback };
  }

  async reloadResources(signal?: AbortSignal): Promise<boolean> {
    const transaction = await this.prepareResourceReload(signal);
    return transaction.commit();
  }

  async beginReplayGraphics(): Promise<{ rollback(): void; commit(): void }> {
    if (this.#previousSpriteBudget || this.#replaySpriteGuard) throw new Error("resource transaction already in progress");
    const epoch = this.#lifecycleEpoch;
    const budget = this.#spriteBudget;
    const sourceGeneration = this.#spriteSourceGeneration;
    const previousResolved = new Map(this.#resolvedSprites);
    const previousDimensions = this.#spriteDimensions;
    const previousDeclarations = this.#spriteDeclarations;
    const previousImages = new Map(this.#spriteImages);
    const previousMutationImages = new Map(this.#resourceMutationSpriteImages);
    const previousPaths = this.#files.snapshotResolvedPaths();
    const previousBackgroundCache = this.#clientBackgroundCache;
    const previousLookupController = this.#spriteLookupController;
    const resolved = [...previousResolved].flatMap(([key, promise]) => {
      const sprite = this.#settledSprites.get(promise);
      return sprite ? [[key, sprite] as const] : [];
    });
    const disposed: CbgSprite[] = [];
    const remember = (sprite: CbgSprite | null): void => {
      if (sprite && this.#disposedClientBackgroundSprites.has(sprite)) disposed.push(sprite);
    };
    for (const sprite of this.#dynamicSprites.values()) remember(sprite);
    for (const { sprite } of this.#retiredSprites.values()) remember(sprite);
    for (const [, sprite] of resolved) remember(sprite);
    for (const layer of this.#cbgLayers) {
      if (layer.kind !== "graphics") remember(layer.normal);
      if (layer.kind === "button") remember(layer.selected);
    }
    const state = {
      dynamic: new Map(this.#dynamicSprites),
      generations: new Map(this.#spriteGenerations),
      nextGeneration: this.#nextSpriteGeneration,
      retired: new Map(this.#retiredSprites),
      retained: new Set(this.#retainedSpriteGenerations),
      disposedStatic: new Set(this.#disposedStaticSprites),
      disposed,
      resolved,
      positions: new Map(this.#spritePositionOverrides),
      animations: new Map(this.#spriteAnimationStarts),
      layers: [...this.#cbgLayers],
      buttonMap: this.#cbgButtonMap,
      order: this.#cbgOrder,
    };
    const candidateState = structuredClone(state);
    const buffers = new Map<number, GraphicsBuffer>();
    for (const [id, buffer] of this.#graphics) {
      const canvas = new OffscreenCanvas(buffer.width, buffer.height);
      const context = canvas.getContext("2d", { willReadFrequently: true });
      if (!context) throw new Error("could not snapshot graphics for replay");
      context.drawImage(buffer.sourceBitmap ?? buffer.canvas, 0, 0);
      context.setTransform(buffer.context.getTransform());
      buffers.set(id, { ...buffer, canvas, context, sourceBitmap: null, font: buffer.font && { ...buffer.font } });
    }
    const candidateSourceGeneration = this.#nextSpriteSourceGeneration++;
    const candidateBudget = { maps: budget.maps.fork(sourceGeneration, candidateSourceGeneration) };
    const candidateBackgroundCache = clientBackgroundCache();
    const candidateLookupController = new AbortController();
    let settle!: () => void;
    const done = new Promise<void>((resolve) => { settle = resolve; });
    const guard: ReplaySpriteGuard = {
      budget,
      sourceGeneration,
      candidateBudget,
      candidateSourceGeneration,
      positions: state.positions,
      animations: state.animations,
      status: "pending",
      done,
      settle,
    };
    for (const promise of previousResolved.values()) {
      if (this.#settledSprites.has(promise)) continue;
      const ticket = this.#spriteLookupTickets.get(promise);
      if (ticket) ticket.guard = guard;
    }
    const replaceMap = <K, V>(target: Map<K, V>, source: Map<K, V>): void => {
      target.clear();
      for (const [key, value] of source) target.set(key, value);
    };
    const replaceSet = <T>(target: Set<T>, source: Set<T>): void => {
      target.clear();
      for (const value of source) target.add(value);
    };
    const installState = (snapshot: typeof state, original: boolean): void => {
      replaceMap(this.#dynamicSprites, snapshot.dynamic);
      replaceMap(this.#spriteGenerations, snapshot.generations);
      this.#nextSpriteGeneration = snapshot.nextGeneration;
      replaceMap(this.#retiredSprites, snapshot.retired);
      replaceSet(this.#retainedSpriteGenerations, snapshot.retained);
      replaceSet(this.#disposedStaticSprites, snapshot.disposedStatic);
      this.#disposedClientBackgroundSprites = new WeakSet(snapshot.disposed);
      this.#resolvedSprites.clear();
      if (original) {
        for (const [key, promise] of previousResolved) {
          this.#resolvedSprites.set(key, promise);
          void promise.then((sprite) => {
            if (!sprite && this.#resolvedSprites.get(key) === promise) this.#resolvedSprites.delete(key);
          }, () => {
            if (this.#resolvedSprites.get(key) === promise) this.#resolvedSprites.delete(key);
          });
        }
      } else {
        for (const [key, sprite] of snapshot.resolved) {
          const promise = Promise.resolve(sprite);
          this.#settledSprites.set(promise, sprite);
          this.#resolvedSprites.set(key, promise);
        }
      }
      replaceMap(this.#spritePositionOverrides, snapshot.positions);
      replaceMap(this.#spriteAnimationStarts, snapshot.animations);
      this.#cbgLayers.splice(0, this.#cbgLayers.length, ...snapshot.layers);
      this.#cbgButtonMap = snapshot.buttonMap;
      this.#cbgOrder = snapshot.order;
    };
    const candidateDimensions: SpriteDimensionsCache = new Map();
    for (const [path, promise] of previousDimensions) {
      let copy!: Promise<readonly [number, number] | null>;
      copy = promise.then((value) => {
        if (!value && candidateDimensions.get(path) === copy) candidateDimensions.delete(path);
        return value;
      }, (error: unknown) => {
        if (candidateDimensions.get(path) === copy) candidateDimensions.delete(path);
        throw error;
      });
      void copy.catch(() => undefined);
      candidateDimensions.set(path, copy);
    }
    this.#replaySpriteGuard = guard;
    this.#previousSpriteBudget = budget;
    this.#spriteBudget = candidateBudget;
    this.#spriteSourceGeneration = candidateSourceGeneration;
    this.#retainedClientBackgroundCache = previousBackgroundCache;
    this.#clientBackgroundCache = candidateBackgroundCache;
    this.#spriteLookupController = candidateLookupController;
    this.#spriteDimensions = candidateDimensions;
    this.#spriteImages.clear();
    this.#resourceMutationSpriteImages.clear();
    installState(candidateState, false);
    let active = true;
    const releaseBuffers = (): void => {
      for (const buffer of buffers.values()) {
        buffer.canvas.width = 1;
        buffer.canvas.height = 1;
      }
      buffers.clear();
    };
    const releasePrevious = (): void => {
      previousLookupController.abort();
      budget.maps.clear();
      this.discardClientBackgroundCache(previousBackgroundCache);
      this.releaseSpriteImages(previousImages.values());
      this.releaseSpriteImages(previousMutationImages.values());
      if (this.#previousSpriteBudget === budget) this.#previousSpriteBudget = null;
      if (this.#retainedClientBackgroundCache === previousBackgroundCache) this.#retainedClientBackgroundCache = null;
      if (this.#replaySpriteGuard === guard) this.#replaySpriteGuard = null;
    };
    return {
      commit: () => {
        if (!active) return;
        active = false;
        guard.status = "commit";
        guard.settle();
        releasePrevious();
        releaseBuffers();
      },
      rollback: () => {
        if (!active) return;
        active = false;
        if (epoch !== this.#lifecycleEpoch || this.#spriteBudget !== candidateBudget) {
          guard.status = "commit";
          guard.settle();
          releasePrevious();
          releaseBuffers();
          return;
        }
        candidateLookupController.abort();
        candidateBudget.maps.clear();
        this.discardClientBackgroundCache(candidateBackgroundCache);
        this.releaseSpriteImages(this.#spriteImages.values());
        this.releaseSpriteImages(this.#resourceMutationSpriteImages.values());
        this.#spriteBudget = budget;
        this.#previousSpriteBudget = null;
        this.#spriteSourceGeneration = sourceGeneration;
        this.#clientBackgroundCache = previousBackgroundCache;
        this.#retainedClientBackgroundCache = null;
        this.#spriteLookupController = previousLookupController;
        this.#resourceMutationGeneration += 1;
        this.#files.restoreResolvedPaths(previousPaths);
        for (const buffer of this.#graphics.values()) {
          buffer.active = false;
          buffer.sourceBitmap?.close();
        }
        this.#graphics.clear();
        for (const [id, buffer] of buffers) this.#graphics.set(id, buffer);
        buffers.clear();
        for (const key of this.#graphicsFileBitmaps.keys()) this.evictGraphicsFileCache(key);
        this.clearSpriteCaches(false);
        this.invalidateDynamicSpriteImages(false);
        for (const image of this.#graphicsImages.values()) this.releaseGeneratedImage(image);
        this.#graphicsImages.clear();
        this.#spriteDimensions = previousDimensions;
        this.#spriteDeclarations = previousDeclarations;
        if (previousDeclarations) void previousDeclarations.catch(() => {
          if (this.#spriteDeclarations === previousDeclarations) this.#spriteDeclarations = null;
        });
        installState(state, true);
        restoreSpriteCache(this.#spriteImages, previousImages);
        restoreSpriteCache(this.#resourceMutationSpriteImages, previousMutationImages);
        guard.status = "rollback";
        guard.settle();
        if (this.#replaySpriteGuard === guard) this.#replaySpriteGuard = null;
        this.#imageInvalidator?.();
        this.#cbgInvalidator?.(true);
      },
    };
  }

  dispose(): void {
    memoryOverlayListeners(this.#overlay).delete(this.#overlayListener);
    this.#lifecycleEpoch += 1;
    this.#disposeController.abort();
    this.#spriteBudget.maps.clear();
    this.#previousSpriteBudget?.maps.clear();
    this.stopBgm();
    this.stopSounds();
    if (this.#audioContext) {
      void this.#audioContext.close().catch(() => undefined);
      this.#audioContext = null;
    }
    for (const buffer of this.#graphics.values()) {
      buffer.active = false;
      buffer.sourceBitmap?.close();
      buffer.sourceBitmap = null;
    }
    this.#graphics.clear();
    for (const bitmap of this.#graphicsFileBitmaps.values()) {
      void bitmap.then(
        (value) => value?.close(),
        () => undefined,
      );
    }
    this.#graphicsFileBitmaps.clear();
    this.#graphicsFileBitmapPixels.clear();
    this.discardClientBackgroundCache(this.#clientBackgroundCache);
    this.#resourceRenderState = null;
    if (this.#retainedClientBackgroundCache) {
      this.discardClientBackgroundCache(this.#retainedClientBackgroundCache);
      this.#retainedClientBackgroundCache = null;
    }
    this.#cbgLayers.length = 0;
    this.#cbgButtonMap = null;
    this.#cbgInvalidator = null;
    this.#spritePositionOverrides.clear();
    this.#spriteAnimationStarts.clear();
    this.invalidateDynamicSpriteImages();
    for (const image of this.#graphicsImages.values()) this.releaseGeneratedImage(image);
    this.#graphicsImages.clear();
    this.#dynamicSprites.clear();
    this.#retiredSprites.clear();
    this.#retainedSpriteGenerations.clear();
    for (const url of this.#generatedSpriteUrls.keys()) URL.revokeObjectURL(url);
    this.#generatedSpriteUrls.clear();
    this.clearFonts();
    this.invalidateSprites();
  }

  private clearFonts(): void {
    const fonts = globalThis.document?.fonts;
    if (fonts) for (const face of this.#fontFaces) fonts.delete(face);
    this.#fontFaces.clear();
    this.#fontFamilies.clear();
    this.#fontAvailability.clear();
  }

  private canAllocateGraphics(width: number, height: number): boolean {
    if (this.#graphics.size >= MAX_GRAPHICS_BUFFERS) return false;
    return this.canRetainGraphics(width, height);
  }

  private canCacheGraphicsBitmap(key: string, width: number, height: number): boolean {
    if (this.#graphicsFileBitmapPixels.has(key)) return true;
    return this.canRetainGraphics(width, height);
  }

  private ensureGraphicsFileCapacity(
    currentPath: string,
    width: number,
    height: number,
  ): boolean {
    const currentKey = bitmapCacheKey(currentPath);
    while (!this.canAllocateGraphics(width, height)) {
      const victim = [...this.#graphicsFileBitmaps.keys()].find(
        (key) => key !== currentKey && !this.#pendingGraphicsFileBitmaps.has(key),
      );
      if (!victim) return false;
      this.evictGraphicsFileCache(victim);
    }
    return true;
  }

  private ensureGraphicsFileCacheCapacity(): boolean {
    while (
      this.#graphicsFileBitmaps.size > MAX_GRAPHICS_BUFFERS ||
      !this.graphicsFileCacheWithinBudget()
    ) {
      const victim = [...this.#graphicsFileBitmaps.keys()].find(
        (key) => !this.#pendingGraphicsFileBitmaps.has(key),
      );
      if (!victim) return false;
      this.evictGraphicsFileCache(victim);
    }
    return true;
  }

  private graphicsFileCacheWithinBudget(): boolean {
    let pixels = 0;
    for (const value of this.#graphicsFileBitmapPixels.values()) {
      pixels += value;
      if (pixels > MAX_GRAPHICS_TOTAL_PIXELS) return false;
    }
    return pixels <= MAX_GRAPHICS_TOTAL_PIXELS;
  }

  private releaseGraphicsFileCache(path: string): boolean {
    const key = bitmapCacheKey(path);
    if (!this.#graphicsFileBitmaps.has(key)) return false;
    this.#graphicsFileBitmaps.delete(key);
    this.#graphicsFileBitmapPixels.delete(key);
    return true;
  }

  private canRetainGraphics(width: number, height: number): boolean {
    if (this.#graphics.size + this.#graphicsFileBitmapPixels.size >= MAX_GRAPHICS_BUFFERS) {
      return false;
    }
    let pixels = width * height;
    for (const buffer of this.#graphics.values()) {
      pixels += buffer.width * buffer.height;
      if (pixels > MAX_GRAPHICS_TOTAL_PIXELS) return false;
    }
    for (const cached of this.#graphicsFileBitmapPixels.values()) {
      pixels += cached;
      if (pixels > MAX_GRAPHICS_TOTAL_PIXELS) return false;
    }
    return pixels <= MAX_GRAPHICS_TOTAL_PIXELS;
  }

  private async createGraphicsSprite(
    arguments_: readonly RuntimeValue[],
  ): Promise<number> {
    const key = spriteKey(stringValue(arguments_[0]));
    const graphicsId = integerValue(arguments_[1]);
    if (!key || (await this.spriteNameDeclared(key))) return 0;
    const parent = this.#graphics.get(graphicsId);
    if (!parent) return 0;
    const [cropX, cropY, width, height] =
      arguments_.length === 2
        ? [0, 0, parent.width, parent.height]
        : [
            integerValue(arguments_[2]),
            integerValue(arguments_[3]),
            integerValue(arguments_[4]),
            integerValue(arguments_[5]),
          ];
    graphicsInt32(cropX, 3);
    graphicsInt32(cropY, 4);
    graphicsInt32(width, 5);
    graphicsInt32(height, 6);
    const left = Math.min(cropX, cropX + width);
    const top = Math.min(cropY, cropY + height);
    const right = Math.max(cropX, cropX + width);
    const bottom = Math.max(cropY, cropY + height);
    if (
      width === 0 ||
      height === 0 ||
      left >= parent.width ||
      top >= parent.height ||
      right <= 0 ||
      bottom <= 0
    ) {
      throw new Error(
        "SPRITECREATE crop rectangle does not intersect the parent Graphics",
      );
    }
    if (!graphicsDimensionsAllowed(Math.abs(width), Math.abs(height))) {
      throw new Error("SPRITECREATE dimensions out of range");
    }
    const generation = this.#nextSpriteGeneration++;
    this.#spriteGenerations.set(key, generation);
    this.#dynamicSprites.set(key, {
      kind: "graphics",
      generation,
      graphicsId,
      cropX,
      cropY,
      cropWidth: width,
      cropHeight: height,
      width: Math.abs(width),
      height: Math.abs(height),
      x: 0,
      y: 0,
    });
    this.invalidateDynamicSpriteImage(key);
    return 1;
  }

  private async createAnimeSprite(
    arguments_: readonly RuntimeValue[],
  ): Promise<number> {
    const key = spriteKey(stringValue(arguments_[0]));
    if (!key || (await this.spriteNameDeclared(key))) return 0;
    const width = integerValue(arguments_[1]);
    const height = integerValue(arguments_[2]);
    if (
      !graphicsDimensionsAllowed(width, height) ||
      width <= 0 ||
      height <= 0
    ) {
      throw new Error(
        `SPRITEANIMECREATE dimensions out of range: ${width}×${height}`,
      );
    }
    const generation = this.#nextSpriteGeneration++;
    this.#spriteGenerations.set(key, generation);
    this.#dynamicSprites.set(key, {
      kind: "anime",
      generation,
      width,
      height,
      x: 0,
      y: 0,
      frames: [],
      animationStart: null,
    });
    this.invalidateDynamicSpriteImage(key);
    return 1;
  }

  private addAnimeFrame(
    arguments_: readonly RuntimeValue[],
    spriteIdentity?: number,
  ): number {
    const key = spriteKey(stringValue(arguments_[0]));
    if (!this.spriteIdentityMatches(key, spriteIdentity)) return 0;
    const retired = this.retiredSprite(key, spriteIdentity);
    if (retired && (!isDynamicSprite(retired) || retired.kind !== "anime")) return 0;
    const sprite = retired ?? this.#dynamicSprites.get(key);
    if (
      !sprite ||
      sprite.kind !== "anime" ||
      sprite.frames.length >= MAX_SPRITE_ANIMATION_FRAMES
    ) return 0;
    const graphicsId = integerValue(arguments_[1]);
    const parent = this.#graphics.get(graphicsId);
    if (!parent) return 0;
    const cropX = integerValue(arguments_[2]);
    const cropY = integerValue(arguments_[3]);
    const width = integerValue(arguments_[4]);
    const height = integerValue(arguments_[5]);
    const x = integerValue(arguments_[6]);
    const y = integerValue(arguments_[7]);
    const delay = integerValue(arguments_[8]);
    if (
      width <= 0 ||
      height <= 0 ||
      cropX < 0 ||
      cropY < 0 ||
      cropX + width > parent.width ||
      cropY + height > parent.height ||
      delay <= 0 ||
      delay > 0x7fff_ffff
    ) {
      return 0;
    }
    sprite.frames.push(clipRuntimeAnimeFrame({
      graphicsId,
      cropX,
      cropY,
      width,
      height,
      x,
      y,
      delay,
    }, sprite.width, sprite.height));
    this.invalidateDynamicSpriteImage(key);
    this.#cbgInvalidator?.();
    return 1;
  }

  private async disposeSprite(name: string): Promise<number> {
    const key = spriteKey(name);
    if (!key) return 0;
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      if (!this.dynamicSpriteCreated(dynamic)) return 0;
      this.retireSprite(key, dynamic);
      if (dynamic.kind === "anime") dynamic.frames.length = 0;
      else this.#disposedClientBackgroundSprites.add(dynamic);
      this.#dynamicSprites.delete(key);
      this.#spriteGenerations.delete(key);
      this.invalidateDynamicSpriteImage(key);
      this.#cbgInvalidator?.();
      return 1;
    }
    if (this.#disposedStaticSprites.has(key)) return 0;
    const sprite = await this.resolveSprite(key);
    if (!sprite) return 0;
    this.retireSprite(key, sprite);
    this.#disposedClientBackgroundSprites.add(sprite);
    this.advanceSpriteGeneration(key);
    this.#disposedStaticSprites.add(key);
    this.#spritePositionOverrides.delete(key);
    this.#spriteAnimationStarts.delete(key);
    const image = this.#spriteImages.get(key);
    if (image) {
      this.#spriteImages.delete(key);
      this.releaseSpriteImages([image]);
    }
    const mutationImage = this.#resourceMutationSpriteImages.get(key);
    if (mutationImage) {
      this.#resourceMutationSpriteImages.delete(key);
      this.releaseSpriteImages([mutationImage]);
    }
    this.releaseUnusedClientBackgroundBitmaps();
    this.#cbgInvalidator?.();
    this.#imageInvalidator?.();
    return 1;
  }

  private async disposeAllSprites(includeStatic: boolean): Promise<number> {
    const dynamicCount = this.#dynamicSprites.size;
    const disposedStaticCount = this.#disposedStaticSprites.size;
    this.invalidateDynamicSpriteImages(false);
    for (const [key, sprite] of this.#dynamicSprites) {
      this.retireSprite(key, sprite);
      this.#spriteGenerations.delete(key);
    }
    this.#dynamicSprites.clear();
    try {
      if (!includeStatic) {
        for (const key of this.#disposedStaticSprites) {
          this.#resolvedSprites.delete(key);
          this.advanceSpriteGeneration(key);
        }
        this.#disposedStaticSprites.clear();
        this.#cbgInvalidator?.();
        return dynamicCount - disposedStaticCount;
      }
      this.#spritePositionOverrides.clear();
      this.#spriteAnimationStarts.clear();
      this.releaseSpriteImages(this.#spriteImages.values());
      this.releaseSpriteImages(this.#resourceMutationSpriteImages.values());
      this.#spriteImages.clear();
      this.#resourceMutationSpriteImages.clear();
      const declarations = await this.cachedSpriteDeclarations();
      const sprites = await Promise.all(
        [...declarations.keys()].map(
          async (key) => [key, await this.resolveSprite(key)] as const,
        ),
      );
      let staticCount = 0;
      for (const [key, sprite] of sprites) {
        if (this.#disposedStaticSprites.has(key)) continue;
        if (!sprite) continue;
        this.retireSprite(key, sprite);
        this.advanceSpriteGeneration(key);
        this.#disposedStaticSprites.add(key);
        staticCount += 1;
      }
      this.releaseUnusedClientBackgroundBitmaps();
      this.#cbgInvalidator?.();
      return dynamicCount + staticCount;
    } finally {
      this.#imageInvalidator?.();
    }
  }

  private async positionSprite(
    name: string,
    x: number,
    y: number,
    relative: boolean,
    spriteIdentity?: number,
    signal?: AbortSignal,
  ): Promise<number> {
    signal?.throwIfAborted();
    const key = spriteKey(name);
    if (!this.spriteIdentityMatches(key, spriteIdentity)) return 0;
    const retired = this.retiredSprite(key, spriteIdentity);
    if (retired) {
      point([0, x, y], 1);
      retired.x = relative ? (retired.x + x) | 0 : x;
      retired.y = relative ? (retired.y + y) | 0 : y;
      this.#cbgInvalidator?.();
      return 1;
    }
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      if (spriteIdentity === undefined && !this.dynamicSpriteCreated(dynamic)) return 0;
      point([0, x, y], 1);
      dynamic.x = relative ? (dynamic.x + x) | 0 : x;
      dynamic.y = relative ? (dynamic.y + y) | 0 : y;
      this.invalidateDynamicSpriteImage(key);
      this.#cbgInvalidator?.();
      return 1;
    }
    if (this.#disposedStaticSprites.has(key)) return 0;
    const sprite = await this.resolveSprite(key, signal);
    if (!sprite || this.#disposedStaticSprites.has(key) || !this.spriteIdentityMatches(key, spriteIdentity)) return 0;
    signal?.throwIfAborted();
    point([0, x, y], 1);
    sprite.x = relative ? (sprite.x + x) | 0 : x;
    sprite.y = relative ? (sprite.y + y) | 0 : y;
    this.#spritePositionOverrides.set(key, { x: sprite.x, y: sprite.y });
    for (const cache of [this.#spriteImages, this.#resourceMutationSpriteImages]) {
      const pending = cache.get(key);
      if (pending) void pending.then((image) => {
        if (!image || cache.get(key) !== pending || this.#disposedStaticSprites.has(key)) return;
        image.x = sprite.x;
        image.y = sprite.y;
        if ("frames" in sprite) {
          for (const frame of image.frames ?? []) {
            const source = this.#staticSpriteFrames.get(frame);
            if (!source) continue;
            frame.x = (sprite.x + source.x) | 0;
            frame.y = (sprite.y + source.y) | 0;
          }
        }
        this.#imageInvalidator?.();
      }).catch(() => undefined);
    }
    this.#cbgInvalidator?.();
    this.#imageInvalidator?.();
    return 1;
  }

  private dynamicSpriteCreated(sprite: DynamicSprite): boolean {
    return sprite.kind === "anime" || this.#graphics.has(sprite.graphicsId);
  }

  private spriteGeneration(key: string): number {
    const existing = this.#spriteGenerations.get(key);
    if (existing !== undefined) return existing;
    const generation = this.#nextSpriteGeneration++;
    this.#spriteGenerations.set(key, generation);
    return generation;
  }

  private advanceSpriteGeneration(key: string): void {
    if (!this.#spriteGenerations.has(key)) return;
    this.#spriteGenerations.set(key, this.#nextSpriteGeneration++);
  }

  private spriteIdentityMatches(
    key: string | null,
    expected: number | undefined,
  ): boolean {
    if (expected === undefined) return true;
    if (!key) return false;
    const retired = this.#retiredSprites.get(expected);
    if (retired) return retired.key === key;
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) return dynamic.generation === expected;
    if (this.#disposedStaticSprites.has(key)) return false;
    return this.#spriteGenerations.get(key) === expected;
  }

  private retiredSprite(
    key: string,
    expected: number | undefined,
  ): CbgSprite | null {
    if (expected === undefined || expected === 0) return null;
    const retired = this.#retiredSprites.get(expected);
    return retired?.key === key ? retired.sprite : null;
  }

  private retireSprite(key: string, sprite: CbgSprite): void {
    const generation = "kind" in sprite
      ? sprite.generation
      : this.#spriteGenerations.get(key);
    if (
      generation === undefined ||
      !this.#retainedSpriteGenerations.has(generation)
    ) return;
    this.#retiredSprites.set(generation, { key, generation, sprite });
  }

  private retiredSpriteUsable(
    key: string,
    expected: number | undefined,
  ): CbgSprite | null {
    const sprite = this.retiredSprite(key, expected);
    if (!sprite) return null;
    return "kind" in sprite && sprite.kind === "anime" ? sprite : null;
  }

  private async dynamicSpriteImage(
    sprite: DynamicSprite,
    key: string,
  ): Promise<SpriteImage | null> {
    if (!this.dynamicSpriteCreated(sprite)) return null;
    if (sprite.kind === "graphics") {
      const url = await this.graphicsRegionUrl(
        sprite.graphicsId,
        sprite.cropX,
        sprite.cropY,
        sprite.cropWidth,
        sprite.cropHeight,
        sprite.width,
        sprite.height,
        0,
        0,
      );
      return url
        ? {
            url,
            width: sprite.width,
            height: sprite.height,
            x: sprite.x,
            y: sprite.y,
          }
        : null;
    }
    const frames: SpriteImageFrame[] = [];
    for (const frame of sprite.frames) {
      const left = Math.max(0, frame.x);
      const top = Math.max(0, frame.y);
      const sourceX = frame.cropX + Math.max(0, -frame.x);
      const sourceY = frame.cropY + Math.max(0, -frame.y);
      const width = Math.min(
        frame.width - Math.max(0, -frame.x),
        sprite.width - left,
      );
      const height = Math.min(
        frame.height - Math.max(0, -frame.y),
        sprite.height - top,
      );
      if (width <= 0 || height <= 0) {
        frames.push({
          url: "",
          width: 0,
          height: 0,
          x: (sprite.x + frame.x) | 0,
          y: (sprite.y + frame.y) | 0,
          delay: frame.delay,
        });
        continue;
      }
      const url = await this.graphicsRegionUrl(
        frame.graphicsId,
        sourceX,
        sourceY,
        width,
        height,
        width,
        height,
        0,
        0,
      );
      if (!url) {
        this.releaseSpriteImageValue({ width: sprite.width, height: sprite.height, x: 0, y: 0, frames });
        return null;
      }
      frames.push({
        url,
        width,
        height,
        x: (sprite.x + left) | 0,
        y: (sprite.y + top) | 0,
        delay: frame.delay,
      });
    }
    return { width: sprite.width, height: sprite.height, x: 0, y: 0, frames, animationState: () => {
      const current = this.#dynamicSprites.get(key);
      return animationState(current?.kind === "anime" && current.generation === sprite.generation ? current : sprite);
    } };
  }

  private async createGraphicsFromFile(
    id: number,
    filename: string,
    projectRelative: boolean,
    signal?: AbortSignal,
  ): Promise<number> {
    const epoch = this.#lifecycleEpoch;
    const linked = linkAbortSignals(this.#disposeController.signal, signal);
    try {
      linked.signal.throwIfAborted();
      if (/^(?:\/|[a-z]:[\\/])/i.test(filename)) {
        throw new Error(
          "GCREATEFROMFILE cannot access native absolute paths in a browser",
        );
      }
      const requestedPath = normalizePath(
        projectRelative ? filename : `resources/${filename}`,
      );
      const path = await this.#files.resolveReadPath(requestedPath, linked.signal);
      if (path === null || epoch !== this.#lifecycleEpoch) return 0;
      const bitmap = await this.graphicsFileBitmap(path, linked.signal);
      linked.signal.throwIfAborted();
      if (!bitmap || epoch !== this.#lifecycleEpoch) return 0;
      if (!graphicsDimensionsAllowed(bitmap.width, bitmap.height)) {
        return 0;
      }
      let releasedCache = false;
      if (!this.ensureGraphicsFileCapacity(path, bitmap.width, bitmap.height)) {
        releasedCache = this.releaseGraphicsFileCache(path);
        if (!releasedCache || !this.canAllocateGraphics(bitmap.width, bitmap.height)) {
          if (releasedCache) bitmap.close();
          return 0;
        }
      }
      let copy: ImageBitmap;
      try {
        copy = await abortableHostWait(
          createImageBitmap(bitmap),
          linked.signal,
          (late) => late.close(),
        );
      } catch {
        if (releasedCache) bitmap.close();
        linked.signal.throwIfAborted();
        return 0;
      }
      if (releasedCache) bitmap.close();
      if (linked.signal.aborted || epoch !== this.#lifecycleEpoch) {
        copy.close();
        linked.signal.throwIfAborted();
        return 0;
      }
      const created = this.createGraphicsFromBitmap(id, copy, true, epoch);
      if (!created) copy.close();
      return created;
    } catch (error) {
      if (this.#disposeController.signal.aborted && !signal?.aborted) return 0;
      throw error;
    } finally {
      linked.cleanup();
    }
  }

  private async createGraphicsFromBytes(
    id: number,
    data: Uint8Array,
    epoch = this.#lifecycleEpoch,
    signal?: AbortSignal,
    memoryOverlayGeneration = this.#memoryOverlayGeneration,
  ): Promise<number> {
    signal?.throwIfAborted();
    const dimensions = encodedImageDimensions(data);
    if (dimensions && !graphicsDimensionsAllowed(...dimensions)) return 0;
    const bitmap = await decodeImageBitmap(data);
    if (!bitmap) return 0;
    try {
      signal?.throwIfAborted();
      if (
        epoch !== this.#lifecycleEpoch ||
        memoryOverlayGeneration !== this.#memoryOverlayGeneration
      ) return 0;
      return this.createGraphicsFromBitmap(id, bitmap, false, epoch);
    } finally {
      bitmap.close();
    }
  }

  private createGraphicsFromBitmap(
    id: number,
    bitmap: ImageBitmap,
    lazy: boolean,
    epoch = this.#lifecycleEpoch,
  ): number {
    if (epoch !== this.#lifecycleEpoch || this.#graphics.has(id)) return 0;
    if (
      !graphicsDimensionsAllowed(bitmap.width, bitmap.height) ||
      !this.canAllocateGraphics(bitmap.width, bitmap.height)
    ) {
      return 0;
    }
    const canvas = new OffscreenCanvas(lazy ? 1 : bitmap.width, lazy ? 1 : bitmap.height);
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return 0;
    if (!lazy) context.drawImage(bitmap, 0, 0, bitmap.width, bitmap.height);
    this.#graphics.set(id, {
      canvas,
      context,
      sourceBitmap: lazy ? bitmap : null,
      revision: 0,
      width: bitmap.width,
      height: bitmap.height,
      active: true,
      brush: null,
      pen: null,
      penWidth: 0,
      dashStyle: 0,
      dashCap: "butt",
      font: null,
    });
    this.invalidateGraphicsCreation(id);
    return 1;
  }

  private materializeGraphics(buffer: GraphicsBuffer): void {
    const source = buffer.sourceBitmap;
    if (!source) return;
    const canvas = new OffscreenCanvas(buffer.width, buffer.height);
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return;
    context.drawImage(source, 0, 0, buffer.width, buffer.height);
    buffer.canvas = canvas;
    buffer.context = context;
    buffer.sourceBitmap = null;
    source.close();
  }

  private graphicsFileBitmap(
    path: string,
    signal?: AbortSignal,
  ): Promise<ImageBitmap | null> {
    const key = bitmapCacheKey(path);
    const ownerSignal = this.#disposeController.signal;
    let bitmap = this.#graphicsFileBitmaps.get(key);
    if (bitmap) {
      this.#graphicsFileBitmaps.delete(key);
      this.#graphicsFileBitmaps.set(key, bitmap);
    } else {
      let pending!: Promise<ImageBitmap | null>;
      this.#pendingGraphicsFileBitmaps.add(key);
      pending = (async () => {
        const decoded = await this.readProjectBitmap(
          path,
          graphicsDimensionsAllowed,
          ownerSignal,
        );
        if (!decoded) {
          if (this.#graphicsFileBitmaps.get(key) === pending) this.#graphicsFileBitmaps.delete(key);
          return null;
        }
        if (this.#graphicsFileBitmaps.get(key) !== pending) {
          decoded.close();
          return null;
        }
        if (this.#graphicsFileBitmaps.get(key) === pending) {
          this.#graphicsFileBitmapPixels.set(key, decoded.width * decoded.height);
          if (!this.ensureGraphicsFileCacheCapacity()) {
            this.#graphicsFileBitmaps.delete(key);
            this.#graphicsFileBitmapPixels.delete(key);
            decoded.close();
            return null;
          }
        }
        return decoded;
      })().catch((error) => {
        if (this.#graphicsFileBitmaps.get(key) === pending) {
          this.#graphicsFileBitmaps.delete(key);
          this.#graphicsFileBitmapPixels.delete(key);
        }
        throw error;
      }).finally(() => {
        if (
          !this.#graphicsFileBitmaps.has(key) ||
          this.#graphicsFileBitmaps.get(key) === pending
        ) {
          this.#pendingGraphicsFileBitmaps.delete(key);
        }
      });
      bitmap = pending;
      this.#graphicsFileBitmaps.set(key, bitmap);
    }
    return abortableHostWait(bitmap, signal);
  }

  private invalidateGraphicsFile(path: string): void {
    const folded = foldPath(bitmapCacheKey(path));
    for (const key of [...this.#graphicsFileBitmaps.keys()]) {
      if (foldPath(key) !== folded) continue;
      this.evictGraphicsFileCache(key);
    }
  }

  private invalidateMemoryOverlay(paths: readonly string[]): void {
    this.#memoryOverlayGeneration += 1;
    let resourcesChanged = false;
    for (const path of paths) {
      this.invalidateGraphicsFile(path);
      resourcesChanged ||= isResourcePath(path);
    }
    if (resourcesChanged) {
      this.#resourceMutationGeneration += 1;
      this.#spriteSourceGeneration = this.#nextSpriteSourceGeneration++;
      void this.invalidateSprites().catch(() => undefined);
    } else {
      this.#imageInvalidator?.();
    }
  }

  private evictGraphicsFileCache(key: string): void {
    const bitmap = this.#graphicsFileBitmaps.get(key);
    this.#graphicsFileBitmaps.delete(key);
    this.#graphicsFileBitmapPixels.delete(key);
    void bitmap?.then(
      (value) => value?.close(),
      () => undefined,
    );
  }

  private async loadGraphics(
    id: number,
    fileNumber: number,
    requestedPath: string,
    signal?: AbortSignal,
  ): Promise<number> {
    try {
      const epoch = this.#lifecycleEpoch;
      const memoryOverlayGeneration = this.#memoryOverlayGeneration;
      const path = graphicsSavePath(fileNumber, requestedPath);
      if (!path) return 0;
      const data = await this.readFile(path, signal);
      if (
        !data ||
        epoch !== this.#lifecycleEpoch ||
        memoryOverlayGeneration !== this.#memoryOverlayGeneration
      ) return 0;
      return this.createGraphicsFromBytes(
        id,
        data,
        epoch,
        signal,
        memoryOverlayGeneration,
      );
    } catch (error) {
      if (this.#disposeController.signal.aborted && !signal?.aborted) return 0;
      throw error;
    }
  }

  private async saveGraphics(
    buffer: GraphicsBuffer,
    fileNumber: number,
    requestedPath: string,
    signal?: AbortSignal,
  ): Promise<number> {
    const path = graphicsSavePath(fileNumber, requestedPath);
    if (!path) return 0;
    try {
      signal?.throwIfAborted();
      const blob = await buffer.canvas.convertToBlob({ type: "image/png" });
      signal?.throwIfAborted();
      await this.writeFile(
        path,
        new Uint8Array(await blob.arrayBuffer()),
        signal,
      );
      return 1;
    } catch {
      signal?.throwIfAborted();
      return 0;
    }
  }

  private async graphicsRegionUrl(
    graphicsId: number,
    sourceX: number,
    sourceY: number,
    sourceWidth: number,
    sourceHeight: number,
    outputWidth: number,
    outputHeight: number,
    outputX: number,
    outputY: number,
  ): Promise<string | null> {
    if (!graphicsDimensionsAllowed(outputWidth, outputHeight)) return null;
    if (
      !Number.isSafeInteger(sourceX) ||
      !Number.isSafeInteger(sourceY) ||
      !Number.isSafeInteger(sourceWidth) ||
      !Number.isSafeInteger(sourceHeight) ||
      !Number.isSafeInteger(outputX) ||
      !Number.isSafeInteger(outputY)
    ) {
      return null;
    }
    if (!this.reserveGeneratedSprite(outputWidth, outputHeight)) return null;
    try {
      const parent = this.#graphics.get(graphicsId);
      if (!parent) return null;
      this.materializeGraphics(parent);
      const rawLeft = Math.min(sourceX, sourceX + sourceWidth);
      const rawTop = Math.min(sourceY, sourceY + sourceHeight);
      const rawRight = Math.max(sourceX, sourceX + sourceWidth);
      const rawBottom = Math.max(sourceY, sourceY + sourceHeight);
      const left = Math.max(0, rawLeft);
      const top = Math.max(0, rawTop);
      const right = Math.min(parent.canvas.width, rawRight);
      const bottom = Math.min(parent.canvas.height, rawBottom);
      if (right <= left || bottom <= top) return null;
      const canvas = new OffscreenCanvas(outputWidth, outputHeight);
      const context = canvas.getContext("2d");
      if (!context) return null;
      context.drawImage(
        parent.canvas,
        left,
        top,
        right - left,
        bottom - top,
        outputX + ((left - rawLeft) * outputWidth) / (rawRight - rawLeft),
        outputY + ((top - rawTop) * outputHeight) / (rawBottom - rawTop),
        ((right - left) * outputWidth) / (rawRight - rawLeft),
        ((bottom - top) * outputHeight) / (rawBottom - rawTop),
      );
      return this.generatedSpriteUrl(
        await canvas.convertToBlob({ type: "image/png" }),
        outputWidth,
        outputHeight,
      );
    } catch {
      return null;
    } finally {
      this.releaseGeneratedSpriteReservation(outputWidth, outputHeight);
    }
  }

  private async spriteColor(
    name: string,
    x: number,
    y: number,
    spriteIdentity?: number,
    signal?: AbortSignal,
  ): Promise<number> {
    const key = spriteKey(name);
    if (!this.spriteIdentityMatches(key, spriteIdentity)) return -1;
    const retired = this.retiredSprite(key, spriteIdentity);
    const dynamic = retired ? undefined : this.#dynamicSprites.get(key);
    let sprite: SpriteMetadata | null = null;
    if (!retired && !dynamic) {
      if (this.#disposedStaticSprites.has(key)) return -1;
      sprite = await this.resolveSprite(key, signal);
      if (!sprite) return -1;
    }
    if (dynamic && !this.dynamicSpriteCreated(dynamic) && spriteIdentity === undefined) return -1;
    point([0, x, y], 1);
    if (x < 0 || y < 0) return -1;
    if (retired) {
      if (x >= retired.width || y >= retired.height) return -1;
      if ((isDynamicSprite(retired) && retired.kind === "anime") || "frames" in retired) {
        throw new Error("SPRITEGETCOLOR is undefined for animated sprites");
      }
      return 0;
    }
    if (dynamic) {
      if (x >= dynamic.width || y >= dynamic.height) return -1;
      if (!this.dynamicSpriteCreated(dynamic)) {
        return spriteIdentity === undefined ? -1 : 0;
      }
      if (dynamic.kind === "anime") {
        throw new Error("SPRITEGETCOLOR is undefined for animated sprites");
      }
      const parent = this.#graphics.get(dynamic.graphicsId);
      if (!parent) return -1;
      this.materializeGraphics(parent);
      const sourceX = dynamic.cropX + x;
      const sourceY = dynamic.cropY + y;
      if (
        sourceX < 0 ||
        sourceY < 0 ||
        sourceX >= parent.canvas.width ||
        sourceY >= parent.canvas.height
      ) {
        return 0xff_ffff;
      }
      return pixelColor(parent.context, sourceX, sourceY);
    }
    if (!sprite || x >= sprite.width || y >= sprite.height) return -1;
    if ("frames" in sprite) {
      throw new Error("SPRITEGETCOLOR is undefined for animated sprites");
    }
    const sourceX = sprite.cropX + x;
    const sourceY = sprite.cropY + y;
    if (sourceX < 0 || sourceY < 0 || sourceX >= sprite.sourceWidth || sourceY >= sprite.sourceHeight) return 0xff_ffff;
    const budget = this.#spriteBudget;
    const captured = await this.captureSpriteSource(sprite, signal, budget);
    if (!captured) return -1;
    return await budget.maps.sampleArgb(captured.source, sourceX, sourceY, signal) ?? -1;
  }

  private async playRepeated(
    path: string | null,
    repeat: number,
    epoch: number,
    generation: number,
    signal?: AbortSignal,
  ): Promise<AudioHandle | null | { data: Uint8Array } | undefined> {
    if (!path || typeof AudioContext === "undefined") return undefined;
    const normalized = path.replaceAll("\\", "/").replace(/^\/+/, "");
    const resource = /^sound\//i.test(normalized) ? normalized : `sound/${normalized}`;
    const data = await this.readFile(resource, signal);
    const current = (): boolean => !signal?.aborted && epoch === this.#lifecycleEpoch && generation === this.#soundGeneration;
    if (!data || !current()) return null;
    let context: AudioContext;
    let buffer: AudioBuffer;
    try {
      context = this.#audioContext ??= new AudioContext();
      const estimatedSamples = wavDecodedSamples(data, context.sampleRate);
      if (estimatedSamples !== null && estimatedSamples > MAX_AUDIO_BUFFER_SAMPLES - this.#audioBufferSamples) return { data };
      buffer = await abortableHostWait(context.decodeAudioData(data.slice().buffer as ArrayBuffer), signal);
    } catch (error) {
      signal?.throwIfAborted();
      return current() ? { data } : null;
    }
    if (!current()) return null;
    const samples = buffer.length * buffer.numberOfChannels;
    if (!buffer.duration || samples > MAX_AUDIO_BUFFER_SAMPLES - this.#audioBufferSamples) return { data };
    let source: AudioBufferSourceNode;
    let gain: GainNode;
    let audio: HTMLAudioElement;
    try {
      source = context.createBufferSource();
      gain = context.createGain();
      audio = new Audio();
      source.buffer = buffer;
      source.loop = true;
      source.connect(gain).connect(context.destination);
    } catch {
      return { data };
    }
    this.#audioBufferSamples += samples;
    const handle: AudioHandle = {
      audio, url: "", cancelled: false, released: false, ended: null, cancelPlay: null,
      source, gain, releaseBuffer: () => { this.#audioBufferSamples -= samples; },
    };
    setAudioVolume(handle, this.#soundVolume);
    this.#pendingSounds.add(handle);
    const abort = () => stopAudio(handle);
    signal?.addEventListener("abort", abort, { once: true });
    const cancelled = new Promise<false>((resolve) => { handle.cancelPlay = () => resolve(false); });
    const isRunning = () => context.state === "running";
    let started = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      if (!isRunning()) {
        const timedOut = new Promise<"timeout">((resolve) => {
          timer = globalThis.setTimeout(() => resolve("timeout"), AUDIO_CONTEXT_START_TIMEOUT_MS);
        });
        const resumed = await Promise.race([context.resume().then(() => true as const), cancelled, timedOut]);
        if (resumed === "timeout") return current() && !handle.cancelled ? { data } : null;
        if (!resumed) return null;
        if (!isRunning()) return { data };
      }
      if (!current() || handle.cancelled) return null;
      const start = context.currentTime;
      source.start(start);
      source.stop(start + buffer.duration * repeat);
      started = true;
      return handle;
    } catch {
      return current() ? { data } : null;
    } finally {
      if (timer !== null) globalThis.clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
      handle.cancelPlay = null;
      this.#pendingSounds.delete(handle);
      if (!started || !current() || handle.cancelled) stopAudio(handle);
    }
  }

  private async play(
    path: string | null,
    loop: boolean,
    channel: "bgm" | "sound",
    epoch: number,
    generation: number,
    signal?: AbortSignal,
    preparedData?: Uint8Array,
  ): Promise<AudioHandle | null> {
    if (!path) return null;
    const normalized = path.replaceAll("\\", "/").replace(/^\/+/, "");
    const resource = /^sound\//i.test(normalized)
      ? normalized
      : `sound/${normalized}`;
    const data = preparedData ?? await this.readFile(resource, signal);
    const current = (): boolean =>
      !signal?.aborted &&
      epoch === this.#lifecycleEpoch &&
      generation ===
        (channel === "bgm" ? this.#bgmGeneration : this.#soundGeneration);
    if (!data || !current()) return null;
    const url = URL.createObjectURL(
      new Blob([data.slice().buffer as ArrayBuffer], { type: audioMime(path) }),
    );
    const audio = new Audio(url);
    audio.loop = loop;
    audio.volume = channel === "bgm" ? this.#bgmVolume : this.#soundVolume;
    const handle: AudioHandle = {
      audio,
      url,
      cancelled: false,
      released: false,
      ended: null,
      cancelPlay: null,
    };
    const pending = channel === "bgm" ? this.#pendingBgm : this.#pendingSounds;
    pending.add(handle);
    const abort = () => stopAudio(handle);
    signal?.addEventListener("abort", abort, { once: true });
    const cancelled = new Promise<false>((resolve) => {
      handle.cancelPlay = () => resolve(false);
    });
    try {
      const played = await Promise.race([
        audio.play().then(() => true as const),
        cancelled,
      ]);
      if (!played || handle.cancelled || !current()) {
        stopAudio(handle);
        return null;
      }
      return handle;
    } catch (cause) {
      if (handle.cancelled || !current()) {
        stopAudio(handle);
        return null;
      }
      stopAudio(handle);
      throw new Error(`unable to play ${resource}`, { cause });
    } finally {
      signal?.removeEventListener("abort", abort);
      handle.cancelPlay = null;
      pending.delete(handle);
    }
  }

  private async loadSpriteDeclarations(
    signal?: AbortSignal,
  ): Promise<ReadonlyMap<string, readonly SpriteDeclaration[]>> {
    const { paths, found } = await this.listFiles("resources", true, {
      directories: MAX_RESOURCE_DIRECTORIES,
      files: MAX_RESOURCE_FILES,
    }, signal, true);
    signal?.throwIfAborted();
    if (!found) return new Map();
    const resourcePaths = new Set(
      paths.map((path) => caseFoldPath(normalizePath(path))),
    );
    const csvPaths = paths
      .filter((path) => path.toLowerCase().endsWith(".csv"))
      .sort();
    const declarations = new Map<string, SpriteDeclaration[]>();
    for (const csvPath of csvPaths) {
      let data: Uint8Array | null;
      try {
        data = await this.readFile(csvPath, signal);
      } catch (error) {
        signal?.throwIfAborted();
        this.reportResourceWarning(csvPath, 0, error);
        continue;
      }
      if (!data) continue;
      const directory = parentPath(csvPath);
      let animationContext = 0;
      let activeAnimation: string | null = null;
      for (const [lineNumber, source] of decodeProjectText(data)
        .split(/\r?\n/)
        .entries()) {
        signal?.throwIfAborted();
        try {
          const line = source.trim();
          if (!line || line.startsWith(";")) continue;
          const values = line.split(",");
          const [rawName = "", image = ""] = values;
          const name = spriteKey(rawName.trim());
          const imageName = image.trim();
          if (!name || !imageName) continue;
          if (imageName.toUpperCase() === "ANIME") {
            const width = parseSpriteInteger(values[2] ?? "");
            const height = parseSpriteInteger(values[3] ?? "");
            if (width !== null && height !== null && graphicsDimensionsAllowed(width, height)) {
              animationContext += 1;
              activeAnimation = name;
              const entries = declarations.get(name) ?? [];
              entries.push({
                kind: "anime",
                source: csvPath,
                context: animationContext,
                name: rawName.trim(),
                width,
                height,
              });
              declarations.set(name, entries);
            }
            continue;
          }
          const path = resolveRelativePath(directory, imageName);
          if (!resourcePaths.has(caseFoldPath(path))) continue;
          if (activeAnimation === null) {
            animationContext += 1;
          } else if (activeAnimation !== name) {
            const valid = await this.validSpriteDeclaration(path, values, signal);
            if (valid) {
              animationContext += 1;
              activeAnimation = null;
            }
          }
          const entries = declarations.get(name) ?? [];
          entries.push({
            kind: "static",
            source: csvPath,
            context: animationContext,
            name: rawName.trim(),
            path,
            values,
          });
          declarations.set(name, entries);
        } catch (error) {
          signal?.throwIfAborted();
          this.reportResourceWarning(csvPath, lineNumber + 1, error);
        }
      }
    }
    return declarations;
  }

  private async validSpriteDeclaration(
    path: string,
    values: readonly string[],
    signal?: AbortSignal,
  ): Promise<boolean> {
    const dimensions = await this.spriteDimensions(path, signal);
    return dimensions !== null && spriteFrameMetadata(
      values,
      dimensions[0],
      dimensions[1],
      path,
    ) !== null;
  }

  private reportResourceWarning(path: string, line: number, error: unknown): void {
    const detail = error instanceof Error ? error.message : String(error);
    globalThis.console?.warn(
      `Brera resource ${path}${line > 0 ? `:${line}` : ""}: ${detail}`,
    );
  }

  private resolveSprite(
    name: string,
    signal?: AbortSignal,
  ): Promise<SpriteMetadata | null> {
    if (this.#resourceMutations > 0) {
      const owner = linkAbortSignals(this.#disposeController.signal, this.#spriteLookupController.signal);
      const caller = linkAbortSignals(owner.signal, signal);
      return this.loadSprite(name, caller.signal).finally(() => {
        caller.cleanup();
        owner.cleanup();
      });
    }
    let sprite = this.#resolvedSprites.get(name);
    if (!sprite) {
      const owner = linkAbortSignals(this.#disposeController.signal, this.#spriteLookupController.signal);
      const ticket: SpriteLookupTicket = { guard: null };
      const pending = this.loadSprite(name, owner.signal, ticket).finally(owner.cleanup);
      sprite = pending
        .then((value) => {
          this.#settledSprites.set(sprite!, value);
          if (value === null && this.#resolvedSprites.get(name) === sprite) {
            this.#resolvedSprites.delete(name);
          }
          return value;
        })
        .catch((error) => {
          this.#settledSprites.set(sprite!, null);
          if (this.#resolvedSprites.get(name) === sprite) {
            this.#resolvedSprites.delete(name);
          }
          throw error;
        });
      this.#spriteLookupTickets.set(sprite, ticket);
      this.#resolvedSprites.set(name, sprite);
    }
    return abortableHostWait(sprite, signal);
  }

  private async spriteLookupCurrent(
    generation: number,
    budget: SpriteBudget,
    sourceGeneration: number,
    ticket?: SpriteLookupTicket,
    signal?: AbortSignal,
  ): Promise<boolean> {
    if (generation === this.#resourceMutationGeneration) return true;
    const guard = ticket?.guard;
    if (!guard || guard.budget !== budget || guard.sourceGeneration !== sourceGeneration) return false;
    if (guard.status === "pending") await abortableHostWait(guard.done, signal);
    return guard.status === "rollback" && budget === this.#spriteBudget &&
      sourceGeneration === this.#spriteSourceGeneration;
  }

  private async loadSprite(
    name: string,
    signal?: AbortSignal,
    ticket?: SpriteLookupTicket,
  ): Promise<SpriteMetadata | null> {
    for (;;) {
      signal?.throwIfAborted();
      const generation = this.#resourceMutationGeneration;
      const budget = this.#spriteBudget;
      const sourceGeneration = this.#spriteSourceGeneration;
      const dimensionCache = this.#spriteDimensions;
      const declarations = this.#resourceMutations > 0
        ? this.loadSpriteDeclarations(signal)
        : this.cachedSpriteDeclarations(signal);
      let anime: AnimeSpriteMetadata | null = null;
      let animeSource: string | null = null;
      let animeContext: number | null = null;
      const declarationMap = await abortableHostWait(declarations, signal);
      for (const declaration of declarationMap.get(name) ?? []) {
        signal?.throwIfAborted();
        if (generation !== this.#resourceMutationGeneration &&
            !await this.spriteLookupCurrent(generation, budget, sourceGeneration, ticket, signal)) break;
        if (
          anime &&
          (declaration.source !== animeSource || declaration.context !== animeContext)
        ) continue;
        if (declaration.kind === "anime") {
          if (anime) break;
          anime = {
            name: declaration.name,
            width: declaration.width,
            height: declaration.height,
            x: 0,
            y: 0,
            frames: [],
            animationStart: null,
          };
          animeSource = declaration.source;
          animeContext = declaration.context;
          continue;
        }
        const dimensions = await (
          this.#resourceMutations === 0
            ? this.spriteDimensions(declaration.path, signal, budget, sourceGeneration, dimensionCache)
            : this.loadSpriteDimensions(declaration.path, signal, budget, sourceGeneration)
        );
        signal?.throwIfAborted();
        if (!dimensions || !imageDimensionsAllowed(...dimensions)) continue;
        const frame = spriteFrameMetadata(
          declaration.values,
          dimensions[0],
          dimensions[1],
          this.#files.cachedReadPath(declaration.path) ?? declaration.path,
        );
        if (!frame) continue;
        frame.sourceGeneration = sourceGeneration;
        if (anime) {
          if (anime.frames.length >= MAX_SPRITE_ANIMATION_FRAMES) return null;
          anime.frames.push(clipSpriteFrame(frame, anime.width, anime.height));
          continue;
        }
        if (generation !== this.#resourceMutationGeneration &&
            !await this.spriteLookupCurrent(generation, budget, sourceGeneration, ticket, signal)) break;
        return this.applySpriteRuntimeState(name, {
          name: declaration.name,
          ...frame,
        }, ticket, budget, sourceGeneration);
      }
      if (generation === this.#resourceMutationGeneration ||
          await this.spriteLookupCurrent(generation, budget, sourceGeneration, ticket, signal)) {
        return anime ? this.applySpriteRuntimeState(name, anime, ticket, budget, sourceGeneration) : null;
      }
    }
  }

  private applySpriteRuntimeState(
    name: string,
    sprite: SpriteMetadata,
    ticket?: SpriteLookupTicket,
    budget?: SpriteBudget,
    sourceGeneration?: number,
  ): SpriteMetadata {
    const guard = ticket?.guard;
    const preserved = guard && guard.status !== "commit" &&
      guard.budget === budget && guard.sourceGeneration === sourceGeneration;
    const position = (preserved ? guard.positions : this.#spritePositionOverrides).get(name);
    if (position) {
      sprite.x = position.x;
      sprite.y = position.y;
    }
    if ("frames" in sprite) {
      const animationStart = (preserved ? guard.animations : this.#spriteAnimationStarts).get(name);
      if (animationStart !== undefined) sprite.animationStart = animationStart;
    }
    return sprite;
  }

  private rememberSpriteAnimationStart(sprite: SpriteMetadata, budget = this.#spriteBudget): void {
    if (!("frames" in sprite) || sprite.animationStart === null) return;
    if (budget === this.#spriteBudget) this.#spriteAnimationStarts.set(spriteKey(sprite.name), sprite.animationStart);
    else if (this.#replaySpriteGuard?.budget === budget) this.#replaySpriteGuard.animations.set(spriteKey(sprite.name), sprite.animationStart);
  }

  private captureSpriteAnimationStarts(
    layers: readonly ClientBackgroundLayer[],
  ): void {
    const remember = (name: string, sprite: SpriteMetadata | null, identity: number | undefined): void => {
      if (!sprite || !("frames" in sprite) || sprite.animationStart === null) return;
      if (identity === undefined || this.#spriteGenerations.get(name) === identity) this.#spriteAnimationStarts.set(name, sprite.animationStart);
    };
    for (const layer of layers) {
      const candidates = layer.kind === "sprite"
        ? [layer.normal]
        : layer.kind === "button"
          ? [layer.normal, layer.selected]
          : [];
      for (const [index, candidate] of candidates.entries()) {
        if (candidate && this.#disposedClientBackgroundSprites.has(candidate)) continue;
        if (candidate && "name" in candidate && "frames" in candidate) {
          const identity = layer.kind === "sprite" ? layer.spriteIdentity : layer.kind === "button" ? (index === 0 ? layer.normalSpriteIdentity : layer.selectedSpriteIdentity) : undefined;
          remember(spriteKey(candidate.name), candidate, identity);
        }
      }
    }
  }

  private pruneSpriteRuntimeState(
    declarations: ReadonlyMap<string, readonly SpriteDeclaration[]>,
  ): void {
    for (const key of this.#spritePositionOverrides.keys()) {
      if (!declarations.has(key)) this.#spritePositionOverrides.delete(key);
    }
    for (const key of this.#spriteAnimationStarts.keys()) {
      if (!declarations.has(key)) this.#spriteAnimationStarts.delete(key);
    }
  }

  private async spriteNameDeclared(key: string): Promise<boolean> {
    if (this.#dynamicSprites.has(key)) return true;
    if (this.#disposedStaticSprites.has(key)) return false;
    return (await this.resolveSprite(key)) !== null;
  }

  private spriteDimensions(
    path: string,
    signal?: AbortSignal,
    budget = this.#spriteBudget,
    sourceGeneration = this.#spriteSourceGeneration,
    cache = this.#spriteDimensions,
  ): Promise<readonly [number, number] | null> {
    if (this.#resourceMutations > 0) {
      return abortableHostWait(this.loadSpriteDimensions(path, signal, budget, sourceGeneration), signal);
    }
    const ownerSignal = this.#disposeController.signal;
    let dimensions = cache.get(path);
    if (dimensions) return abortableHostWait(dimensions, signal);
    const pending = this.loadSpriteDimensions(path, ownerSignal, budget, sourceGeneration);
    dimensions = pending.then((value) => {
      if (!value && cache.get(path) === dimensions) cache.delete(path);
      return value;
    }, (error: unknown) => {
      if (cache.get(path) === dimensions) cache.delete(path);
      throw error;
    });
    cache.set(path, dimensions);
    return abortableHostWait(dimensions, signal);
  }

  private async loadSpriteDimensions(
    path: string,
    signal?: AbortSignal,
    budget = this.#spriteBudget,
    sourceGeneration = this.#spriteSourceGeneration,
  ): Promise<readonly [number, number] | null> {
    const resolved = await this.#files.resolveReadPath(path, signal);
    if (!resolved) return null;
    path = resolved;
    const existing = await budget.maps.dimensions(path, sourceGeneration);
    if (existing) return existing;
    const data = await this.readFile(path, signal);
    if (!data) return null;
    const encoded = encodedImageDimensions(data);
    if (encoded && !imageDimensionsAllowed(...encoded)) return null;
    try {
      const bitmap = await decodeImageBitmapWithSignal(data, path, signal);
      if (!bitmap) return null;
      const [width, height] = [bitmap.width, bitmap.height];
      bitmap.close();
      const captured = await budget.maps.capture(path, sourceGeneration, width, height, signal, data);
      return captured ? [captured.source.width, captured.source.height] : null;
    } catch (error) {
      signal?.throwIfAborted();
      return null;
    }
  }

  private async captureSpriteSource(frame: SpriteFrameMetadata, signal?: AbortSignal, budget: SpriteBudget = this.#spriteBudget, sourceGeneration = this.#spriteSourceGeneration) {
    const generation = frame.sourceGeneration ?? sourceGeneration;
    const cached = this.#files.cachedReadPath(frame.path);
    const resolved = budget.maps.has(frame.path, generation) ? frame.path : cached || await this.#files.resolveReadPath(frame.path, signal);
    if (!resolved) return null;
    frame = { ...frame, path: resolved };
    const guard = this.#replaySpriteGuard;
    if (guard?.status === "pending" && budget === guard.candidateBudget &&
        sourceGeneration === guard.candidateSourceGeneration &&
        (generation === guard.candidateSourceGeneration || generation === guard.sourceGeneration) &&
        !budget.maps.has(frame.path, generation) && guard.budget.maps.has(frame.path, guard.sourceGeneration)) {
      try {
        const original = await guard.budget.maps.capture(frame.path, guard.sourceGeneration, frame.sourceWidth, frame.sourceHeight, signal);
        if (!this.spriteBudgetCurrent(budget, sourceGeneration)) throw new DOMException("Sprite source changed", "AbortError");
        if (original) return budget.maps.capture(frame.path, generation, frame.sourceWidth, frame.sourceHeight, signal, original.data);
      } catch (error) {
        signal?.throwIfAborted();
        this.#disposeController.signal.throwIfAborted();
        if (!(error instanceof DOMException && error.name === "AbortError") || !this.spriteBudgetCurrent(budget, sourceGeneration)) throw error;
      }
    }
    return budget.maps.capture(frame.path, generation, frame.sourceWidth, frame.sourceHeight, signal);
  }

  private async readProjectBitmap(
    path: string,
    dimensionsAllowed: (width: number, height: number) => boolean,
    signal?: AbortSignal,
  ): Promise<ImageBitmap | null> {
    const data = await this.readFile(path, signal);
    if (!data) return null;
    const encoded = encodedImageDimensions(data);
    if (encoded && !dimensionsAllowed(...encoded)) return null;
    return decodeImageBitmapWithSignal(data, path, signal);
  }

  private async loadSpriteImage(
    name: string,
    signal?: AbortSignal,
    budget: SpriteBudget = this.#spriteBudget,
  ): Promise<SpriteImage | null> {
    const sourceGeneration = this.#spriteSourceGeneration;
    const metadata = await this.resolveSprite(name, signal);
    if (!metadata) return null;
    if (!this.spriteBudgetCurrent(budget, sourceGeneration)) return null;
    if ("frames" in metadata) {
      const frames: SpriteImageFrame[] = [];
      try {
        for (const frame of metadata.frames) {
          const captured = frame.empty ? null : await this.captureSpriteSource(frame, signal, budget, sourceGeneration);
          const url = captured ? await this.cropSprite(frame, captured.data, signal, budget) : null;
          if (!url && !frame.empty) {
            this.releaseSpriteImageValue({ width: metadata.width, height: metadata.height, x: 0, y: 0, frames });
            return null;
          }
          const image: SpriteImageFrame = {
            url: url ?? "",
            width: frame.cropWidth,
            height: frame.cropHeight,
            x: (metadata.x + frame.x) | 0,
            y: (metadata.y + frame.y) | 0,
            delay: frame.delay,
          };
          this.#staticSpriteFrames.set(image, frame);
          frames.push(image);
        }
      } catch (error) {
        this.releaseSpriteImageValue({ width: metadata.width, height: metadata.height, x: 0, y: 0, frames });
        throw error;
      }
      const image = frames.length
        ? { width: metadata.width, height: metadata.height, x: 0, y: 0, frames, animationState: () => {
            const state = animationState(metadata);
            this.rememberSpriteAnimationStart(metadata, budget);
            return state;
          } }
        : null;
      if (!this.spriteBudgetCurrent(budget, sourceGeneration)) {
        this.releaseSpriteImageValue(image);
        return null;
      }
      return image;
    }
    const captured = await this.captureSpriteSource(metadata, signal, budget, sourceGeneration);
    if (!captured) return null;
    const mapSource = captured.source;
    const url = await this.cropSprite(metadata, captured.data, signal, budget);
    const image = url
      ? {
          url,
          width: metadata.width,
          height: metadata.height,
          x: metadata.x,
          y: metadata.y,
          sampleColor: this.staticSpriteSampler(metadata, mapSource, budget),
        }
      : null;
    if (!this.spriteBudgetCurrent(budget, sourceGeneration)) {
      this.releaseSpriteImageValue(image);
      return null;
    }
    return image;
  }

  private spriteBudgetCurrent(budget: SpriteBudget, sourceGeneration: number): boolean {
    if (budget === this.#spriteBudget && sourceGeneration === this.#spriteSourceGeneration) return true;
    const guard = this.#replaySpriteGuard;
    if (guard) return guard.status === "pending" && guard.budget === budget && guard.sourceGeneration === sourceGeneration;
    return budget === this.#previousSpriteBudget && sourceGeneration === this.#resourceRenderState?.sourceGeneration;
  }

  private staticSpriteSampler(frame: SpriteFrameMetadata, source: ImageMapSource, budget: SpriteBudget) {
    return async (x: number, y: number, signal?: AbortSignal): Promise<number> => {
      const sourceX = frame.cropX + x;
      const sourceY = frame.cropY + y;
      if (sourceX < 0 || sourceY < 0 || sourceX >= frame.sourceWidth || sourceY >= frame.sourceHeight) return 0xff_ffff;
      return budget.maps.sample(source, sourceX, sourceY, signal);
    };
  }

  private async cropSprite(
    frame: SpriteFrameMetadata,
    data: Uint8Array,
    signal?: AbortSignal,
    budget: SpriteBudget = this.#spriteBudget,
  ): Promise<string | null> {
    signal?.throwIfAborted();
    if (frame.empty) return null;
    if (!this.reserveGeneratedSprite(frame.cropWidth, frame.cropHeight, budget)) return null;
    try {
      const bitmap = await decodeImageBitmapWithSignal(data, frame.path, signal);
      if (!bitmap) return null;
      try {
        const canvas = new OffscreenCanvas(frame.cropWidth, frame.cropHeight);
        const context = canvas.getContext("2d");
        if (!context) return null;
        context.drawImage(
          bitmap,
          frame.cropX,
          frame.cropY,
          frame.cropWidth,
          frame.cropHeight,
          0,
          0,
          frame.cropWidth,
          frame.cropHeight,
        );
        return this.generatedSpriteUrl(
          await canvas.convertToBlob({ type: "image/png" }),
          frame.cropWidth,
          frame.cropHeight,
          budget,
        );
      } catch {
        return null;
      } finally {
        bitmap.close();
      }
    } finally {
      this.releaseGeneratedSpriteReservation(frame.cropWidth, frame.cropHeight, budget);
    }
  }

  private beginResourceMutation(): void {
    this.#resourceMutations += 1;
    this.#resourceMutationGeneration += 1;
    this.#spriteSourceGeneration = this.#nextSpriteSourceGeneration++;
    this.invalidateSprites(false, false);
  }

  private async endResourceMutation(committed: boolean): Promise<void> {
    this.#resourceMutations -= 1;
    this.#resourceMutationGeneration += 1;
    this.#spriteSourceGeneration = this.#nextSpriteSourceGeneration++;
    const outermost = this.#resourceMutations === 0;
    const generation = this.#resourceMutationGeneration;
    await this.invalidateSprites(committed, outermost);
    if (
      committed &&
      outermost &&
      this.#resourceMutations === 0 &&
      generation === this.#resourceMutationGeneration
    ) {
      try {
        this.pruneSpriteRuntimeState(await this.cachedSpriteDeclarations());
      } catch {
        // The next sprite lookup reports resource parsing failures.
      }
    }
  }

  private invalidateSprites(
    resetDisposals = true,
    refreshClientBackground = true,
  ): Promise<void> {
    const images = [
      ...this.#spriteImages.values(),
      ...this.#resourceMutationSpriteImages.values(),
    ];
    this.invalidateClientBackgroundBitmaps();
    this.clearSpriteCaches(resetDisposals);
    this.#resourceMutationSpriteImages.clear();
    this.releaseSpriteImages(images);
    this.#imageInvalidator?.();
    return refreshClientBackground
      ? this.refreshClientBackgroundAfterInvalidation()
      : Promise.resolve();
  }

  private refreshClientBackgroundAfterInvalidation(): Promise<void> {
    const previous = [...this.#cbgLayers];
    if (!previous.length) {
      this.#cbgInvalidator?.();
      return Promise.resolve();
    }
    const epoch = this.#lifecycleEpoch;
    const generation = this.#resourceMutationGeneration;
    return this.refreshClientBackgroundLayers(previous).then((refreshed) => {
      if (
        epoch !== this.#lifecycleEpoch ||
        generation !== this.#resourceMutationGeneration ||
        this.#cbgLayers.length !== previous.length ||
        previous.some((layer, index) => this.#cbgLayers[index] !== layer)
      ) return;
      this.#cbgLayers.splice(0, this.#cbgLayers.length, ...refreshed);
      this.releaseUnusedClientBackgroundBitmaps();
      this.#cbgInvalidator?.();
    }).catch(() => {
      if (
        epoch === this.#lifecycleEpoch &&
        generation === this.#resourceMutationGeneration &&
        this.#cbgLayers.length === previous.length &&
        previous.every((layer, index) => this.#cbgLayers[index] === layer)
      ) {
        const cleared = previous.map((layer) =>
          layer.kind === "graphics"
            ? layer
            : layer.kind === "sprite"
              ? { ...layer, normal: null }
              : { ...layer, normal: null, selected: null },
        );
        this.#cbgLayers.splice(0, this.#cbgLayers.length, ...cleared);
        this.releaseUnusedClientBackgroundBitmaps();
        this.#cbgInvalidator?.();
      }
    });
  }

  private clearSpriteCaches(resetDisposals = true): void {
    this.#resolvedSprites.clear();
    this.#spriteDeclarations = null;
    this.#spriteDimensions.clear();
    if (resetDisposals) {
      for (const key of this.#disposedStaticSprites) {
        this.advanceSpriteGeneration(key);
      }
      this.#disposedStaticSprites.clear();
    }
    this.#spriteImages.clear();
  }

  private releaseSpriteImages(
    images: Iterable<Promise<SpriteImage | null>>,
  ): void {
    for (const image of images) {
      void image.then(
        (value) => this.releaseSpriteImageValue(value),
        () => undefined,
      );
    }
  }

  private releaseSpriteImageValue(value: SpriteImage | null): void {
    if (value?.url) this.revokeGeneratedUrl(value.url);
    for (const frame of value?.frames ?? []) this.revokeGeneratedUrl(frame.url);
  }

  private async clientBackground(
    command: GraphicsCommand,
    arguments_: readonly RuntimeValue[],
    signal?: AbortSignal,
    spriteIdentity?: number,
    selectedSpriteIdentity?: number,
  ): Promise<number> {
    const epoch = this.#lifecycleEpoch;
    const resourceGeneration = this.#resourceMutationGeneration;
    const ensureCurrent = (): boolean => {
      signal?.throwIfAborted();
      return epoch === this.#lifecycleEpoch && resourceGeneration === this.#resourceMutationGeneration;
    };
    if (!ensureCurrent()) return 0;
    const args = arguments_.map(integerValue);
    let resetSelection = false;
    switch (command) {
      case "cbgClear":
        this.#cbgLayers.length = 0;
        this.#cbgOrder = 0;
        this.#cbgButtonMap = null;
        this.releaseUnusedClientBackgroundBitmaps();
        resetSelection = true;
        break;
      case "cbgClearButton":
        for (let index = this.#cbgLayers.length - 1; index >= 0; index -= 1) {
          if (this.#cbgLayers[index]?.kind === "button")
            this.#cbgLayers.splice(index, 1);
        }
        this.#cbgButtonMap = null;
        this.releaseUnusedClientBackgroundBitmaps();
        resetSelection = true;
        break;
      case "cbgRemoveButtonMap":
        this.#cbgButtonMap = null;
        resetSelection = true;
        break;
      case "cbgRemoveRange": {
        const minimum = Number(BigInt.asIntN(32, BigInt(integerBitmaskValue(arguments_[0]))));
        const maximum = Number(BigInt.asIntN(32, BigInt(integerBitmaskValue(arguments_[1]))));
        if (minimum <= maximum) {
          for (let index = this.#cbgLayers.length - 1; index >= 0; index -= 1) {
            const z = this.#cbgLayers[index]?.z ?? 0;
            if (z >= minimum && z <= maximum) this.#cbgLayers.splice(index, 1);
          }
        }
        this.releaseUnusedClientBackgroundBitmaps();
        break;
      }
      case "cbgSetButtonMap": {
        graphicsId(args[0] ?? -1);
        const map = this.#graphics.get(args[0] ?? -1);
        if (!map?.active) return 0;
        if (args[0] === this.#cbgButtonMap) return 1;
        this.#cbgButtonMap = args[0] ?? -1;
        resetSelection = true;
        break;
      }
      case "cbgSetGraphics": {
        if (this.#cbgLayers.length >= MAX_CLIENT_BACKGROUND_LAYERS) return 0;
        graphicsId(args[0] ?? -1);
        const buffer = this.#graphics.get(args[0] ?? -1);
        if (!buffer?.active) return 0;
        this.#cbgLayers.push({
          kind: "graphics",
          id: args[0] ?? -1,
          width: buffer.width,
          height: buffer.height,
          x: graphicsInt32(args[1] ?? 0, 2),
          y: graphicsInt32(args[2] ?? 0, 3),
          z: cbgDepth(args[3] ?? 0, 4),
          order: this.#cbgOrder++,
        });
        this.sortClientBackground();
        break;
      }
      case "cbgSetSprite": {
        if (this.#cbgLayers.length >= MAX_CLIENT_BACKGROUND_LAYERS) return 0;
        const name = stringValue(arguments_[0]);
        const normal = await abortableHostWait(
          this.resolveClientBackgroundSprite(name, signal, spriteIdentity),
          signal,
        );
        if (!ensureCurrent()) return 0;
        if (!normal || !this.clientBackgroundSpriteFits(normal) || this.#cbgLayers.length >= MAX_CLIENT_BACKGROUND_LAYERS) return 0;
        if (!this.spriteIdentityMatches(spriteKey(name), spriteIdentity)) return 0;
        if (
          spriteIdentity !== undefined &&
          this.retiredSprite(spriteKey(name), spriteIdentity) &&
          !this.retiredSpriteUsable(spriteKey(name), spriteIdentity)
        ) return 0;
        this.#cbgLayers.push({
          kind: "sprite",
          name,
          normal,
          ...(spriteIdentity === undefined ? {} : { spriteIdentity }),
          x: graphicsInt32(args[1] ?? 0, 2),
          y: graphicsInt32(args[2] ?? 0, 3),
          z: cbgDepth(args[3] ?? 0, 4),
          order: this.#cbgOrder++,
        });
        this.sortClientBackground();
        break;
      }
      case "cbgSetButtonSprite": {
        if (this.#cbgLayers.length >= MAX_CLIENT_BACKGROUND_LAYERS) return 0;
        const button = args[0] ?? -1;
        if (button < 0 || button > 0xff_ffff) return 0;
        const normalName = stringValue(arguments_[1]);
        const selectedName = stringValue(arguments_[2]);
        const [normal, selected] = await Promise.all([
          abortableHostWait(
            this.resolveClientBackgroundSprite(normalName, signal, spriteIdentity, true),
            signal,
          ),
          abortableHostWait(
            this.resolveClientBackgroundSprite(
              selectedName,
              signal,
              selectedSpriteIdentity,
              true,
            ),
            signal,
          ),
        ]);
        if (!ensureCurrent()) return 0;
        if ((normal && !this.clientBackgroundSpriteFits(normal)) || (selected && !this.clientBackgroundSpriteFits(selected))) return 0;
        if (this.#cbgLayers.length >= MAX_CLIENT_BACKGROUND_LAYERS) return 0;
        this.#cbgLayers.push({
          kind: "button",
          button,
          normalName,
          selectedName,
          normal,
          selected,
          ...(spriteIdentity === undefined
            ? {}
            : { normalSpriteIdentity: spriteIdentity }),
          ...(selectedSpriteIdentity === undefined
            ? {}
            : { selectedSpriteIdentity }),
          x: graphicsInt32(args[3] ?? 0, 4),
          y: graphicsInt32(args[4] ?? 0, 5),
          z: cbgDepth(args[5] ?? 0, 6),
          tooltip: arguments_.length === 7 ? stringValue(arguments_[6]) : "",
          order: this.#cbgOrder++,
        });
        this.sortClientBackground();
        break;
      }
      default:
        throw new Error(`invalid CBG command: ${command}`);
    }
    this.#cbgInvalidator?.(resetSelection);
    return 1;
  }

  private sortClientBackground(): void {
    this.#cbgLayers.sort(
      (left, right) => right.z - left.z || left.order - right.order,
    );
  }

  private refreshClientBackgroundLayers(
    layers: readonly ClientBackgroundLayer[],
    signal?: AbortSignal,
  ): Promise<ClientBackgroundLayer[]> {
    const resolve = async (name: string, identity: number | undefined, previous: CbgSprite | null): Promise<CbgSprite | null> => {
      if (previous && !this.#disposedClientBackgroundSprites.has(previous) && identity !== undefined && this.#spriteGenerations.get(spriteKey(name)) !== identity) {
        if (this.#previousSpriteBudget && !("kind" in previous)) {
          for (const frame of "frames" in previous ? previous.frames : [previous]) {
            if (frame.sourceGeneration !== undefined) this.#spriteBudget.maps.retainSource(this.#previousSpriteBudget.maps, frame.path, frame.sourceGeneration);
          }
        }
        return previous;
      }
      return this.resolveClientBackgroundSprite(name, signal, identity);
    };
    return Promise.all(layers.map(async (layer) => {
      signal?.throwIfAborted();
      if (layer.kind === "graphics") return layer;
      if (layer.kind === "sprite") {
        return {
          ...layer,
          normal: await resolve(
            layer.name,
            layer.spriteIdentity,
            layer.normal,
          ),
        };
      }
      const [normal, selected] = await Promise.all([
        resolve(
          layer.normalName,
          layer.normalSpriteIdentity,
          layer.normal,
        ),
        resolve(
          layer.selectedName,
          layer.selectedSpriteIdentity,
          layer.selected,
        ),
      ]);
      return { ...layer, normal, selected };
    }));
  }

  private async drawClientBackgroundSprite(
    context: GraphicsContext,
    sprite: CbgSprite,
    x: number,
    y: number,
    clientHeight: number,
    current: () => boolean,
    signal?: AbortSignal,
  ): Promise<number | null> {
    if (this.#disposedClientBackgroundSprites.has(sprite)) return null;
    if ("kind" in sprite) {
      if (!this.dynamicSpriteCreated(sprite)) return null;
      let deadline: number | null = null;
      const drawn = await this.drawDynamicSprite(context, sprite, [
        x,
        y + clientHeight - sprite.height,
        sprite.width,
        sprite.height,
      ], undefined, true, current, signal, (value) => { deadline = value; });
      return !drawn ? -1 : deadline;
    }
    return this.drawCachedStaticSprite(
      context,
      sprite,
      [
        x,
        y + clientHeight - sprite.height,
        sprite.width,
        sprite.height,
      ],
      current,
      signal,
    );
  }

  private async clientBackgroundBitmap(
    frame: SpriteFrameMetadata,
    signal?: AbortSignal,
    retainForDraw = false,
    renderState: ResourceRenderState | null = null,
  ): Promise<ClientBackgroundBitmapLease | null> {
    const ownerSignal = this.#disposeController.signal;
    const cache = renderState?.cache ?? this.#clientBackgroundCache;
    const budget = renderState?.budget ?? this.#spriteBudget;
    const sourceGeneration = renderState?.sourceGeneration ?? this.#spriteSourceGeneration;
    const generation = frame.sourceGeneration ?? sourceGeneration;
    let key = cache.paths.get(frame);
    if (!key) {
      let path = budget.maps.has(frame.path, generation) ? frame.path : this.#files.cachedReadPath(frame.path);
      if (path === null) return null;
      if (!path) path = await abortableHostWait(this.#files.resolveReadPath(frame.path, ownerSignal), signal) ?? undefined;
      if (!path) return null;
      key = `${generation}:${bitmapCacheKey(path)}`;
    }
    return cache.acquire(frame, key, async (readSignal) => {
      const captured = await this.captureSpriteSource(frame, readSignal, budget, sourceGeneration);
      return captured?.data ?? null;
    }, signal, retainForDraw);
  }

  private discardClientBackgroundCache(cache: ClientBackgroundCache): void {
    cache.dispose();
  }

  private invalidateClientBackgroundBitmaps(cache = this.#clientBackgroundCache): void {
    cache.clear();
  }

  private releaseUnusedClientBackgroundBitmaps(): void {
    const retained = new Set<string>();
    const add = (sprite: CbgSprite | null): void => {
      if (!sprite || "kind" in sprite || this.#disposedClientBackgroundSprites.has(sprite)) return;
      if ("frames" in sprite) {
        for (const frame of sprite.frames) {
          retained.add(this.#clientBackgroundCache.paths.get(frame) ?? bitmapCacheKey(frame.path));
        }
      } else {
        retained.add(this.#clientBackgroundCache.paths.get(sprite) ?? bitmapCacheKey(sprite.path));
      }
    };
    for (const layer of this.#cbgLayers) {
      if (layer.kind === "sprite") add(layer.normal);
      if (layer.kind === "button") {
        add(layer.normal);
        add(layer.selected);
      }
    }
    this.#clientBackgroundCache.retain(retained);
  }

  private async resolveClientBackgroundSprite(
    name: string,
    signal?: AbortSignal,
    spriteIdentity?: number,
    allowUncreated = false,
  ): Promise<CbgSprite | null> {
    const key = spriteKey(name);
    if (!key) return null;
    if (spriteIdentity !== undefined) {
      if (spriteIdentity === 0) return null;
      const retired = this.retiredSprite(key, spriteIdentity);
      if (retired) return retired;
      if (!this.spriteIdentityMatches(key, spriteIdentity)) return null;
    }
    const dynamic = this.#dynamicSprites.get(key);
    if (dynamic) {
      return (allowUncreated && spriteIdentity !== undefined) || this.dynamicSpriteCreated(dynamic)
        ? dynamic
        : null;
    }
    if (this.#disposedStaticSprites.has(key)) return null;
    return this.resolveSprite(key, signal);
  }

  private clientBackgroundSpriteFits(sprite: CbgSprite): boolean {
    if (isDynamicSprite(sprite)) return true;
    const frames = "frames" in sprite ? sprite.frames : [sprite];
    return frames.every((frame) => frame.empty || this.#clientBackgroundCache.canRender(frame));
  }

  private stopBgm(): void {
    this.#bgmGeneration += 1;
    for (const handle of this.#pendingBgm) stopAudio(handle);
    if (!this.#bgm) return;
    stopAudio(this.#bgm);
    this.#bgm = null;
  }

  private cancelPendingBgm(): void {
    this.#bgmGeneration += 1;
    for (const handle of this.#pendingBgm) stopAudio(handle);
  }

  private stopSounds(): void {
    this.#soundGeneration += 1;
    for (const handle of this.#pendingSounds) stopAudio(handle);
    for (const handle of this.#soundSlots) if (handle) stopAudio(handle);
    this.#soundSlots.fill(null);
  }

  private assignSoundSlot(handle: AudioHandle): void {
    let slot = this.#soundSlots.findIndex((value) => value === null);
    if (slot < 0) slot = 0;
    const previous = this.#soundSlots[slot];
    if (previous) stopAudio(previous);
    this.#soundSlots[slot] = handle;
  }

  private releaseSoundSlot(handle: AudioHandle): void {
    const slot = this.#soundSlots.indexOf(handle);
    if (slot >= 0) this.#soundSlots[slot] = null;
  }
}

export class LocalProjectHost extends ProjectHost {
  constructor(root: FileSystemDirectoryHandle, memoryOnly: () => boolean) {
    super(new LocalFileProvider(root), memoryOnly);
  }
}

interface GraphicsBuffer {
  canvas: OffscreenCanvas;
  context: OffscreenCanvasRenderingContext2D;
  sourceBitmap: ImageBitmap | null;
  revision: number;
  width: number;
  height: number;
  active: boolean;
  brush: number | null;
  pen: number | null;
  penWidth: number;
  dashStyle: number;
  dashCap: GraphicsDashCap;
  font: GraphicsFont | null;
}

type GraphicsDashCap = "butt" | "round" | "triangle";

type GraphicsContext =
  OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D;

const MAX_TRIANGLE_DASH_CAPS = 16_384;

function drawTriangleCappedLine(
  context: GraphicsContext,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  color: number,
  width: number,
  style: number,
): void {
  const pattern = dashPattern(style, width);
  context.strokeStyle = argb(color);
  context.lineWidth = width;
  context.lineCap = "butt";
  context.setLineDash(pattern);
  context.beginPath();
  context.moveTo(x1, y1);
  context.lineTo(x2, y2);
  context.stroke();
  if (pattern.length === 0 || width <= 0) return;

  const dx = x2 - x1;
  const dy = y2 - y1;
  const length = Math.hypot(dx, dy);
  if (!Number.isFinite(length) || length <= 0) return;
  const visible = visibleLineRange(context, x1, y1, x2, y2, width, length);
  if (!visible) return;

  const cycleLength = pattern.reduce((sum, value) => sum + value, 0);
  if (cycleLength <= 0) return;
  const firstCycle = Math.max(0, Math.floor(Math.max(0, visible[0] - width) / cycleLength));
  const lastDistance = Math.min(length, visible[1] + width);
  const ux = dx / length;
  const uy = dy / length;
  const halfWidth = width / 2;
  let caps = 0;
  context.fillStyle = argb(color);
  context.beginPath();
  cycle: for (let cycle = firstCycle; cycle * cycleLength <= lastDistance; cycle += 1) {
    let dashStart = cycle * cycleLength;
    for (let index = 0; index < pattern.length; index += 2) {
      const start = dashStart;
      const end = Math.min(length, start + (pattern[index] ?? 0));
      if (start >= length || start > lastDistance) break cycle;
      if (end > start && end >= visible[0] - width && start <= visible[1] + width) {
        triangleCap(context, x1, y1, ux, uy, halfWidth, start, -1);
        caps += 1;
        triangleCap(context, x1, y1, ux, uy, halfWidth, end, 1);
        caps += 1;
        if (caps >= MAX_TRIANGLE_DASH_CAPS) break cycle;
      }
      dashStart += (pattern[index] ?? 0) + (pattern[index + 1] ?? 0);
    }
  }
  context.fill();
}

function triangleCap(
  context: GraphicsContext,
  x: number,
  y: number,
  ux: number,
  uy: number,
  halfWidth: number,
  distance: number,
  direction: -1 | 1,
): void {
  const cx = x + ux * distance;
  const cy = y + uy * distance;
  context.moveTo(cx - uy * halfWidth, cy + ux * halfWidth);
  context.lineTo(cx + uy * halfWidth, cy - ux * halfWidth);
  context.lineTo(
    cx + ux * halfWidth * direction,
    cy + uy * halfWidth * direction,
  );
  context.closePath();
}

function visibleLineRange(
  context: GraphicsContext,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  margin: number,
  length: number,
): readonly [number, number] | null {
  if (!context.getTransform || !context.canvas) return [0, length];
  const transform = context.getTransform();
  const startX = transform.a * x1 + transform.c * y1 + transform.e;
  const startY = transform.b * x1 + transform.d * y1 + transform.f;
  const endX = transform.a * x2 + transform.c * y2 + transform.e;
  const endY = transform.b * x2 + transform.d * y2 + transform.f;
  const dx = endX - startX;
  const dy = endY - startY;
  let first = 0;
  let last = 1;
  const clipAxis = (origin: number, delta: number, minimum: number, maximum: number): boolean => {
    if (delta === 0) return origin >= minimum && origin <= maximum;
    const a = (minimum - origin) / delta;
    const b = (maximum - origin) / delta;
    first = Math.max(first, Math.min(a, b));
    last = Math.min(last, Math.max(a, b));
    return first <= last;
  };
  if (
    !clipAxis(startX, dx, -margin, context.canvas.width + margin) ||
    !clipAxis(startY, dy, -margin, context.canvas.height + margin)
  ) return null;
  return [first * length, last * length];
}

type ClientBackgroundLayer =
  | {
      kind: "graphics";
      id: number;
      width: number;
      height: number;
      x: number;
      y: number;
      z: number;
      order: number;
    }
  | {
      kind: "sprite";
      name: string;
      normal: CbgSprite | null;
      spriteIdentity?: number;
      x: number;
      y: number;
      z: number;
      order: number;
    }
  | {
      kind: "button";
      button: number;
      normalName: string;
      selectedName: string;
      normal: CbgSprite | null;
      selected: CbgSprite | null;
      normalSpriteIdentity?: number;
      selectedSpriteIdentity?: number;
      tooltip: string;
      x: number;
      y: number;
      z: number;
      order: number;
    };

type CbgSprite = DynamicSprite | SpriteMetadata;

interface RetiredSprite {
  key: string;
  generation: number;
  sprite: CbgSprite;
}

function sfntFamilies(data: Uint8Array): string[] {
  if (data.byteLength < 28) return [];
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const tableCount = view.getUint16(4);
  if (12 + tableCount * 16 > data.byteLength) return [];
  let offset = -1;
  let length = 0;
  for (let index = 0; index < tableCount; index += 1) {
    const record = 12 + index * 16;
    if (ascii(data, record, 4) !== "name") continue;
    offset = view.getUint32(record + 8);
    length = view.getUint32(record + 12);
    break;
  }
  if (offset < 0 || length < 6 || offset + length > data.byteLength)
    return [];
  const count = view.getUint16(offset + 2);
  const strings = offset + view.getUint16(offset + 4);
  if (offset + 6 + count * 12 > offset + length || strings > offset + length)
    return [];
  const families = new Map<string, { family: string; score: number }>();
  for (let index = 0; index < count; index += 1) {
    const record = offset + 6 + index * 12;
    const platform = view.getUint16(record);
    const language = view.getUint16(record + 4);
    const name = view.getUint16(record + 6);
    if (name !== 1 && name !== 16) continue;
    const size = view.getUint16(record + 8);
    const start = strings + view.getUint16(record + 10);
    if (start + size > offset + length) continue;
    const family = decodeSfntName(
      data.subarray(start, start + size),
      platform,
    ).trim();
    if (!family) continue;
    const score =
      (name === 16 ? 0 : 4) +
      (platform === 3 ? 0 : 2) +
      (language === 0x409 ? 0 : 1);
    const key = family.toLowerCase();
    const previous = families.get(key);
    if (!previous || score < previous.score) families.set(key, { family, score });
  }
  return [...families.values()].sort((left, right) => left.score - right.score).map(({ family }) => family);
}

function sfntDescriptors(data: Uint8Array): FontFaceDescriptors {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data.length < 12) return {};
  const count = view.getUint16(4);
  if (12 + count * 16 > data.length) return {};
  let weight = 400;
  let italic = false;
  for (let i = 0; i < count; i++) {
    const record = 12 + i * 16;
    const tag = ascii(data, record, 4);
    const offset = view.getUint32(record + 8);
    const length = view.getUint32(record + 12);
    if (offset + length > data.length) continue;
    if (tag === "OS/2" && length >= 64) {
      const value = view.getUint16(offset + 4);
      if (value >= 1 && value <= 1000) weight = value;
      italic = (view.getUint16(offset + 62) & 1) !== 0;
    } else if (tag === "head" && length >= 46) {
      italic ||= (view.getUint16(offset + 44) & 2) !== 0;
    }
  }
  return { weight: String(weight), style: italic ? "italic" : "normal" };
}

function decodeSfntName(data: Uint8Array, platform: number): string {
  if (platform === 0 || platform === 3) {
    let value = "";
    for (let index = 0; index + 1 < data.length; index += 2) {
      value += String.fromCharCode(
        ((data[index] ?? 0) << 8) | (data[index + 1] ?? 0),
      );
    }
    return value;
  }
  try {
    return new TextDecoder(platform === 1 ? "macintosh" : "utf-8").decode(data);
  } catch {
    return String.fromCharCode(...data);
  }
}

function ascii(data: Uint8Array, offset: number, length: number): string {
  return String.fromCharCode(...data.subarray(offset, offset + length));
}

function measureGraphicsText(
  canvas: OffscreenCanvas,
  text: string,
  font: GraphicsFont,
): { width: number; height: number } {
  const context = canvas.getContext("2d");
  if (!context) return { width: 0, height: 0 };
  context.save();
  context.font = graphicsCanvasFont(font);
  const metrics = context.measureText(text);
  context.restore();
  const height =
    metrics.fontBoundingBoxAscent + metrics.fontBoundingBoxDescent ||
    metrics.actualBoundingBoxAscent + metrics.actualBoundingBoxDescent ||
    font.size;
  return {
    width: Math.trunc(metrics.width),
    height: Math.trunc(height),
  };
}

function drawGraphicsText(
  buffer: GraphicsBuffer,
  text: string,
  x: number,
  y: number,
  font: GraphicsFont,
  defaultColor: number,
): { width: number; height: number } {
  const { context } = buffer;
  context.save();
  context.font = graphicsCanvasFont(font);
  context.textBaseline = "top";
  context.fillStyle = argb(buffer.brush ?? defaultColor);
  context.fillText(text, x, y);
  context.strokeStyle = argb(buffer.pen ?? defaultColor);
  context.lineWidth = buffer.pen === null ? 1 : buffer.penWidth;
  context.strokeText(text, x, y);
  const metrics = context.measureText(text);
  const width = Math.trunc(metrics.width);
  const height = Math.trunc(
    metrics.fontBoundingBoxAscent + metrics.fontBoundingBoxDescent ||
      metrics.actualBoundingBoxAscent + metrics.actualBoundingBoxDescent ||
      font.size,
  );
  context.strokeStyle = context.fillStyle;
  context.lineWidth = Math.max(1, Math.trunc(font.size / 16));
  if (font.style & 4) {
    const strikeY = y + Math.trunc(height / 2);
    context.beginPath();
    context.moveTo(x, strikeY);
    context.lineTo(x + width, strikeY);
    context.stroke();
  }
  if (font.style & 8) {
    const underlineY = y + height - context.lineWidth;
    context.beginPath();
    context.moveTo(x, underlineY);
    context.lineTo(x + width, underlineY);
    context.stroke();
  }
  context.restore();
  return { width, height };
}

type DynamicSprite = GraphicsSprite | RuntimeAnimeSprite;

function isDynamicSprite(sprite: CbgSprite): sprite is DynamicSprite {
  return "kind" in sprite;
}

function dynamicSpriteUsesGraphics(sprite: DynamicSprite, id: number): boolean {
  return sprite.kind === "graphics"
    ? sprite.graphicsId === id
    : sprite.frames.some((frame) => frame.graphicsId === id);
}

interface GraphicsSprite {
  kind: "graphics";
  generation: number;
  graphicsId: number;
  cropX: number;
  cropY: number;
  cropWidth: number;
  cropHeight: number;
  width: number;
  height: number;
  x: number;
  y: number;
}

interface RuntimeAnimeSprite {
  kind: "anime";
  generation: number;
  width: number;
  height: number;
  x: number;
  y: number;
  frames: RuntimeAnimeFrame[];
  animationStart: number | null;
}

interface RuntimeAnimeFrame {
  graphicsId: number;
  cropX: number;
  cropY: number;
  width: number;
  height: number;
  x: number;
  y: number;
  delay: number;
}

function clipRuntimeAnimeFrame(
  frame: RuntimeAnimeFrame,
  canvasWidth: number,
  canvasHeight: number,
): RuntimeAnimeFrame {
  const left = Math.max(0, frame.x);
  const top = Math.max(0, frame.y);
  const right = Math.min(canvasWidth, frame.x + frame.width);
  const bottom = Math.min(canvasHeight, frame.y + frame.height);
  if (right <= left || bottom <= top) {
    return { ...frame, width: 0, height: 0 };
  }
  return {
    ...frame,
    width: right - left,
    height: bottom - top,
    x: left,
    y: top,
  };
}

type SpriteMetadata = StaticSpriteMetadata | AnimeSpriteMetadata;

interface AnimeSpriteMetadata {
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  frames: SpriteFrameMetadata[];
  animationStart: number | null;
}

interface StaticSpriteMetadata extends SpriteFrameMetadata {
  name: string;
}

type SpriteDeclaration =
  | { kind: "anime"; source: string; context: number; name: string; width: number; height: number }
  | {
      kind: "static";
      source: string;
      context: number;
      name: string;
      path: string;
      values: readonly string[];
    };

function spriteDestination(
  arguments_: readonly RuntimeValue[],
  width: number,
  height: number,
): readonly [number, number, number, number] | null {
  if (arguments_.length === 2) return [0, 0, width, height];
  const values = arguments_.map(integerValue);
  const [x, y] = point(values, 2);
  if (arguments_.length === 4) return [x, y, width, height];
  const destinationWidth = graphicsInt32(values[4] ?? 0, 5);
  const destinationHeight = graphicsInt32(values[5] ?? 0, 6);
  return destinationWidth === 0 || destinationHeight === 0
    ? null
    : [x, y, destinationWidth, destinationHeight];
}

function commitClientBackground(
  context: CanvasRenderingContext2D,
  frame: OffscreenCanvas,
  width: number,
  height: number,
  size?: { readonly width: number; readonly height: number; readonly scale: number },
): void {
  if (size) {
    if (context.canvas.width !== size.width) context.canvas.width = size.width;
    if (context.canvas.height !== size.height) context.canvas.height = size.height;
    context.setTransform(size.scale, 0, 0, size.scale, 0, 0);
  }
  context.save();
  try {
    const clip = new Path2D();
    clip.rect(0, 0, width, height);
    context.clip(clip);
    context.setTransform(1, 0, 0, 1, 0, 0);
    context.globalAlpha = 1;
    context.globalCompositeOperation = "copy";
    context.filter = "none";
    context.shadowColor = "transparent";
    context.drawImage(frame, 0, 0);
  } finally {
    context.restore();
  }
}

async function drawSpriteRegion(
  context: GraphicsContext,
  source: OffscreenCanvas | ImageBitmap,
  sourceX: number,
  sourceY: number,
  sourceWidth: number,
  sourceHeight: number,
  offsetX: number,
  offsetY: number,
  baseWidth: number,
  baseHeight: number,
  [x, y, width, height]: readonly [number, number, number, number],
  matrix?: readonly number[],
  fitDestination: boolean = false,
  pointMode?: "single" | "anime",
  rawRegion?: ImageArgbRegion | null,
  current: () => boolean = () => true,
  signal?: AbortSignal,
): Promise<void> {
  const sourceLeft = Math.min(sourceX, sourceX + sourceWidth);
  const sourceTop = Math.min(sourceY, sourceY + sourceHeight);
  const drawWidth = Math.abs(sourceWidth);
  const drawHeight = Math.abs(sourceHeight);
  const destination = pointMode
    ? [(x + offsetX) | 0, (y + offsetY) | 0, pointMode === "single" ? baseWidth : drawWidth, pointMode === "single" ? baseHeight : drawHeight] as const
    : fitDestination
    ? [x, y, width, height] as const
    : [
        (x + Math.trunc(Math.imul(offsetX, width) / baseWidth)) | 0,
        (y + Math.trunc(Math.imul(offsetY, height) / baseHeight)) | 0,
        Math.trunc(Math.imul(drawWidth, width) / baseWidth),
        Math.trunc(Math.imul(drawHeight, height) / baseHeight),
      ] as const;
  if (matrix) {
    const transformed = await transformedGraphicsRegion(
      source,
      sourceX,
      sourceY,
      sourceWidth,
      sourceHeight,
      matrix,
      current,
      signal,
      rawRegion,
    );
    if (!current() || !transformed || transformed.kind === "empty") return;
    const target = transformedDestination(transformed, ...destination);
    context.drawImage(transformed.canvas, ...target);
    return;
  }
  if (!current()) return;
  context.drawImage(
    source,
    sourceLeft,
    sourceTop,
    drawWidth,
    drawHeight,
    destination[0],
    destination[1],
    destination[2],
    destination[3],
  );
}

function integerValue(value: RuntimeValue | undefined): number {
  return value?.type === "int" ? Number(value.value) : 0;
}

function integerBitmaskValue(value: RuntimeValue | undefined): number | bigint {
  return value?.type === "int" ? value.value : 0;
}

function stringValue(value: RuntimeValue | undefined): string {
  return value?.type === "string" ? value.value : "";
}

async function decodeImageBitmap(
  data: Uint8Array,
  path = "",
): Promise<ImageBitmap | null> {
  const svg = isSvg(data, path);
  const encoded = svg ? svgDimensions(data) : encodedImageDimensions(data);
  if (svg && !encoded) return null;
  if (encoded && !imageDimensionsAllowed(...encoded)) return null;
  try {
    const bytes = imageDecodeBytes(data);
    const bitmap = await createImageBitmap(
      new Blob(
        [bytes.slice().buffer as ArrayBuffer],
        path ? { type: imageMime(path) } : undefined,
      ),
      { colorSpaceConversion: "none" },
    );
    if (imageDimensionsAllowed(bitmap.width, bitmap.height)) return bitmap;
    bitmap.close();
  } catch {
  }
  return null;
}

async function decodeImageBitmapWithSignal(
  data: Uint8Array,
  path: string,
  signal?: AbortSignal,
): Promise<ImageBitmap | null> {
  const operation = decodeImageBitmap(data, path);
  try {
    return await abortableHostWait(operation, signal);
  } catch (error) {
    void operation.then(
      (bitmap) => bitmap?.close(),
      () => undefined,
    );
    throw error;
  }
}

export function encodedImageDimensions(
  data: Uint8Array,
): readonly [number, number] | null {
  if (isSvg(data)) return svgDimensions(data);
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (
    data.length >= 24 &&
    bytesEqual(data, 0, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
  ) {
    return validDimensions(view.getUint32(16), view.getUint32(20));
  }
  if (
    data.length >= 10 &&
    (bytesEqual(data, 0, [0x47, 0x49, 0x46, 0x38, 0x37, 0x61]) ||
      bytesEqual(data, 0, [0x47, 0x49, 0x46, 0x38, 0x39, 0x61]))
  ) {
    return validDimensions(view.getUint16(6, true), view.getUint16(8, true));
  }
  if (
    data.length >= 20 &&
    bytesEqual(data, 0, [0x52, 0x49, 0x46, 0x46]) &&
    bytesEqual(data, 8, [0x57, 0x45, 0x42, 0x50])
  ) {
    for (let offset = 12; offset + 8 <= data.length;) {
      const size = view.getUint32(offset + 4, true);
      const body = offset + 8;
      if (body + size > data.length) return null;
      if (bytesEqual(data, offset, [0x56, 0x50, 0x38, 0x58]) && size >= 10) {
        return validDimensions(
          1 + uint24(view, body + 4),
          1 + uint24(view, body + 7),
        );
      }
      if (
        bytesEqual(data, offset, [0x56, 0x50, 0x38, 0x4c]) &&
        size >= 5 &&
        data[body] === 0x2f
      ) {
        const bits = view.getUint32(body + 1, true);
        return validDimensions(
          1 + (bits & 0x3fff),
          1 + ((bits >>> 14) & 0x3fff),
        );
      }
      if (
        bytesEqual(data, offset, [0x56, 0x50, 0x38, 0x20]) &&
        size >= 10 &&
        bytesEqual(data, body + 3, [0x9d, 0x01, 0x2a])
      ) {
        return validDimensions(
          view.getUint16(body + 6, true) & 0x3fff,
          view.getUint16(body + 8, true) & 0x3fff,
        );
      }
      offset = body + size + (size & 1);
    }
  }
  if (data.length >= 4 && data[0] === 0xff && data[1] === 0xd8) {
    for (let offset = 2; offset + 4 <= data.length;) {
      if (data[offset] !== 0xff) {
        offset += 1;
        continue;
      }
      const marker = data[offset + 1] ?? 0;
      if (marker === 0xd8 || marker === 0xd9 || marker === 0x01) {
        offset += 2;
        continue;
      }
      const size = view.getUint16(offset + 2);
      if (size < 2 || offset + 2 + size > data.length) return null;
      if (
        (marker >= 0xc0 && marker <= 0xc3) ||
        (marker >= 0xc5 && marker <= 0xc7) ||
        (marker >= 0xc9 && marker <= 0xcb) ||
        (marker >= 0xcd && marker <= 0xcf)
      ) {
        if (size < 7) return null;
        return validDimensions(
          view.getUint16(offset + 7),
          view.getUint16(offset + 5),
        );
      }
      offset += 2 + size;
    }
  }
  return null;
}

function isSvg(data: Uint8Array, path = ""): boolean {
  if (/\.svg$/i.test(path)) return true;
  const prefix = new TextDecoder().decode(data.subarray(0, 1024));
  return /<svg(?:\s|>)/i.test(prefix);
}

function svgDimensions(data: Uint8Array): readonly [number, number] | null {
  if (data.byteLength > MAX_SVG_BYTES) return null;
  const source = new TextDecoder().decode(data);
  const tag = svgRootTag(source);
  if (!tag) return null;
  const attributes = svgAttributes(tag);
  if (!attributes) return null;
  const style = attributes.get("style");
  if (
    svgHasUnresolvedSizing(source, attributes) ||
    (style !== undefined && svgStyleHasUnresolvedSizing(style))
  ) {
    return null;
  }
  const rawWidth = attributes.get("width");
  const rawHeight = attributes.get("height");
  const width = rawWidth === undefined ? null : svgLength(rawWidth);
  const height = rawHeight === undefined ? null : svgLength(rawHeight);
  if (
    (rawWidth !== undefined && width === null) ||
    (rawHeight !== undefined && height === null)
  ) {
    return null;
  }
  if (width !== null && height !== null) return validDimensions(width, height);
  const viewBox = attributes.get("viewBox")
    ?.trim()
    .split(/[\s,]+/)
    .map(Number);
  if (
    viewBox?.length === 4 &&
    viewBox.every(Number.isFinite) &&
    viewBox[2]! > 0 &&
    viewBox[3]! > 0
  ) {
    const viewBoxWidth = viewBox[2]!;
    const viewBoxHeight = viewBox[3]!;
    if (width !== null) {
      return validDimensions(width, Math.ceil(width * (viewBoxHeight / viewBoxWidth)));
    }
    if (height !== null) {
      return validDimensions(Math.ceil(height * (viewBoxWidth / viewBoxHeight)), height);
    }
    const defaultWidth = 300;
    const defaultHeight = 150;
    const ratio = viewBoxWidth / viewBoxHeight;
    return ratio >= defaultWidth / defaultHeight
      ? validDimensions(defaultWidth, Math.ceil(defaultWidth / ratio))
      : validDimensions(Math.ceil(defaultHeight * ratio), defaultHeight);
  }
  return validDimensions(width ?? 300, height ?? 150);
}

function svgHasUnresolvedSizing(source: string, root: ReadonlyMap<string, string>): boolean {
  let depth = 0;
  let cursor = 0;
  const namePattern = /[A-Za-z_][\w:.-]*/y;
  const rootIds = [...root].filter(([key]) => key.split(":").at(-1) === "id").map(([, value]) => value);
  while (cursor < source.length) {
    const start = source.indexOf("<", cursor);
    if (start < 0) break;
    if (source.startsWith("<!--", start)) {
      const end = source.indexOf("-->", start + 4);
      if (end < 0) return true;
      cursor = end + 3;
      continue;
    }
    if (source.startsWith("<![CDATA[", start)) {
      const end = source.indexOf("]]>", start + 9);
      if (end < 0) return true;
      cursor = end + 3;
      continue;
    }
    if (source.startsWith("<?", start)) {
      const end = source.indexOf("?>", start + 2);
      if (end < 0 || /^<\?xml-stylesheet\b/i.test(source.slice(start, end))) return true;
      cursor = end + 2;
      continue;
    }
    if (source.startsWith("<!", start)) {
      const end = svgTagEnd(source, start + 2);
      const declaration = source.slice(start, end + 1);
      if (end < 0 || !/^<!DOCTYPE\s+svg(?:\s+(?:SYSTEM\s+(?:"[^"]*"|'[^']*')|PUBLIC\s+(?:"[^"]*"|'[^']*')\s+(?:"[^"]*"|'[^']*')))?\s*>$/i.test(declaration) || /["']\s*data:/i.test(declaration)) return true;
      cursor = end + 1;
      continue;
    }
    const closing = source[start + 1] === "/";
    namePattern.lastIndex = start + (closing ? 2 : 1);
    const name = namePattern.exec(source)?.[0];
    if (!name) return true;
    const end = svgTagEnd(source, start + name.length + (closing ? 2 : 1));
    if (end < 0) return true;
    if (closing) {
      if (depth === 0) return true;
      depth -= 1;
    } else {
      const localName = name.slice(name.lastIndexOf(":") + 1).toLowerCase();
      if (localName === "style" || localName === "link") return true;
      if (localName === "animate" || localName === "set") {
        const attributes = svgAttributes(source.slice(start, end + 1));
        if (!attributes) return true;
        const attributeName = attributes.get("attributeName")?.trim();
        const property = attributeName?.split(":").at(-1);
        if (!attributeName || attributeName.includes("&") || /^(?:id|href|attributeName)$/i.test(property ?? "")) return true;
        const hrefs = [...attributes].filter(([key]) => key.split(":").at(-1) === "href").map(([, value]) => value);
        const knownChild = hrefs.length > 0 && rootIds.length > 0 &&
          rootIds.every((id) => /^[A-Za-z_][\w.-]*$/.test(id)) &&
          hrefs.every((href) => /^#[A-Za-z_][\w.-]*$/.test(href) && href === hrefs[0] && !rootIds.includes(href.slice(1)));
        const targetsRoot = hrefs.length > 0 ? !knownChild : depth === 1;
        if (targetsRoot && /^(?:width|height|viewbox|style|all|aspect-ratio|(?:min|max)-(?:width|height|inline-size|block-size)|(?:inline|block)-size)$/i.test(property ?? "")) return true;
      }
      let beforeEnd = end - 1;
      while (beforeEnd > start && /\s/.test(source[beforeEnd] ?? "")) beforeEnd -= 1;
      if (source[beforeEnd] !== "/") depth += 1;
    }
    cursor = end + 1;
  }
  return depth !== 0;
}

function svgStyleHasUnresolvedSizing(style: string): boolean {
  return (
    style.includes("\\") ||
    /\/\*|\*\//.test(style) ||
    /&(?:#\d+|#x[\da-f]+|[\w.-]+);/i.test(style) ||
    /\b(?:width|height|(?:min|max)-(?:width|height|inline-size|block-size)|(?:inline|block)-size|all)\s*:/i.test(style)
  );
}

function svgRootTag(source: string): string | null {
  for (let index = 0; index < source.length;) {
    const start = source.indexOf("<", index);
    if (start < 0) return null;
    if (source.slice(index, start).trim() !== "") return null;
    if (source.startsWith("<!--", start)) {
      const end = source.indexOf("-->", start + 4);
      if (end < 0) return null;
      index = end + 3;
      continue;
    }
    if (source.startsWith("<?", start)) {
      const end = source.indexOf("?>", start + 2);
      if (end < 0) return null;
      index = end + 2;
      continue;
    }
    if (source.startsWith("<!", start)) {
      const end = svgTagEnd(source, start + 2);
      if (end < 0) return null;
      index = end + 1;
      continue;
    }
    const name = source.slice(start + 1).match(/^[A-Za-z_][\w:.-]*/)?.[0];
    if (!name) return null;
    const end = svgTagEnd(source, start + 1 + name.length);
    if (end < 0 || name !== "svg") return null;
    return source.slice(start, end + 1);
  }
  return null;
}

function svgTagEnd(source: string, start: number): number {
  let quote = "";
  let brackets = 0;
  for (let index = start; index < source.length; index += 1) {
    const character = source[index];
    if (quote) {
      if (character === quote) quote = "";
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
    } else if (character === "[") {
      brackets += 1;
    } else if (character === "]") {
      brackets = Math.max(0, brackets - 1);
    } else if (character === ">" && brackets === 0) {
      return index;
    }
  }
  return -1;
}

function svgAttributes(tag: string): Map<string, string> | null {
  const attributes = new Map<string, string>();
  const name = tag.match(/^<([A-Za-z_][\w:.-]*)/)?.[1];
  if (!name) return null;
  let index = name.length + 1;
  while (index < tag.length - 1) {
    while (/\s/.test(tag[index] ?? "")) index += 1;
    if (index >= tag.length - 1 || tag[index] === "/") break;
    const match = tag.slice(index).match(/^([A-Za-z_][\w:.-]*)/);
    if (!match) return null;
    index += match[0].length;
    while (/\s/.test(tag[index] ?? "")) index += 1;
    if (tag[index] !== "=") return null;
    index += 1;
    while (/\s/.test(tag[index] ?? "")) index += 1;
    const quote = tag[index];
    if (quote !== '"' && quote !== "'") return null;
    const end = tag.indexOf(quote, index + 1);
    if (end < 0) return null;
    const key = match[1]!;
    if (attributes.has(key)) return null;
    attributes.set(key, tag.slice(index + 1, end));
    index = end + 1;
  }
  return attributes;
}

function svgLength(raw: string): number | null {
  const value = raw.trim().toLowerCase();
  const match = value.match(/^([+-]?(?:\d+\.?\d*|\.\d+))(px|in|cm|mm|pt|pc)?$/);
  if (!match) return null;
  const number = Number(match[1]);
  if (!Number.isFinite(number) || number <= 0) return null;
  const unit = match[2];
  const scale =
    unit === "in"
      ? 96
      : unit === "cm"
        ? 96 / 2.54
        : unit === "mm"
          ? 96 / 25.4
          : unit === "pt"
            ? 96 / 72
            : unit === "pc"
              ? 16
              : 1;
  return Math.ceil(number * scale);
}

function bytesEqual(
  data: Uint8Array,
  offset: number,
  expected: readonly number[],
): boolean {
  return expected.every((value, index) => data[offset + index] === value);
}

function uint24(view: DataView, offset: number): number {
  return (
    view.getUint8(offset) |
    (view.getUint8(offset + 1) << 8) |
    (view.getUint8(offset + 2) << 16)
  );
}

function validDimensions(
  width: number,
  height: number,
): readonly [number, number] | null {
  return Number.isSafeInteger(width) &&
    Number.isSafeInteger(height) &&
    width > 0 &&
    height > 0
    ? [width, height]
    : null;
}
