import type { ConsoleModel } from "./console-model.js";
import { ConsoleRenderer } from "./console-model.js";
import { BackgroundRenderer } from "./background.js";
import { ClientBackgroundRenderer } from "./client-background.js";
import { HtmlLayoutService } from "./html-layout.js";
import { InputState } from "./input-state.js";
import {
  ProjectHost,
  type MemoryWriteOverlay,
} from "./project.js";
import type {
  HostCapabilities,
  RuntimeController,
} from "./runtime-types.js";
import type {
  GraphicsCommand,
  RuntimeValue,
  TextBoxCommand,
} from "./protocol.js";
import type { ConsoleLine, ConsoleSegment } from "./console-types.js";
import type { FileProvider } from "./provider.js";
import { abortableHostWait as abortable } from "./runtime-helpers.js";

export interface RuntimeHostAdapterCallbacks {
  readonly memoryUsage?: (signal?: AbortSignal) => Promise<bigint>;
  readonly presentationError?: (error: unknown) => void;
  readonly presentationRecovered?: () => void;
  readonly outputLog: (
    host: ProjectHost,
    owner: RuntimeController,
    path: string,
    hideInfo: boolean,
    title: string,
    version: string,
    signal?: AbortSignal,
  ) => Promise<void>;
  readonly textBox: (command: TextBoxCommand, text: string | null) => number | string;
  readonly textBoxPosition: (x: number | null, y: number | null, width: number | null) => number;
}

export interface RuntimeHostAdapterOptions {
  readonly provider: FileProvider;
  readonly signal?: AbortSignal;
  readonly memoryOnly: () => boolean;
  readonly overlay: MemoryWriteOverlay;
  readonly consoleElement: HTMLElement | null;
  readonly playfield: HTMLElement | null;
  readonly backgroundCanvas: HTMLCanvasElement | null;
  readonly clientBackgroundBack: HTMLCanvasElement | null;
  readonly clientBackgroundFront: HTMLCanvasElement | null;
  readonly renderer: ConsoleRenderer | null;
  readonly islandRenderer: ConsoleRenderer | null;
  readonly inputState: InputState | null;
  readonly model: ConsoleModel;
  readonly current: () => boolean;
  readonly callbacks: RuntimeHostAdapterCallbacks;
}

export interface RuntimeHostAdapter {
  readonly host: ProjectHost;
  readonly backgrounds: BackgroundRenderer | null;
  readonly clientBackground: ClientBackgroundRenderer | null;
  readonly htmlLayout: HtmlLayoutService | null;
  readonly fontsReady: Promise<number>;
  readonly capabilities: HostCapabilities;
  setRedraw(enabled: boolean, checkpoint?: boolean): void;
  resetRedraw(enabled: boolean): void;
  setOwner(owner: RuntimeController): void;
  dispose(): void;
}

const resolverOwners = new WeakMap<ConsoleRenderer, object>();
const graphicsReads = new Set<GraphicsCommand>([
  "created", "save", "getFont", "getFontSize", "getFontStyle", "getTextSize", "getColor", "getWidth", "getHeight", "getBrush", "getPen", "getPenWidth", "spriteGetColor",
]);

export function createRuntimeHostAdapter(
  options: RuntimeHostAdapterOptions,
): RuntimeHostAdapter {
  const host = new ProjectHost(
    options.provider,
    options.memoryOnly,
    options.overlay,
  );
  let backgrounds: BackgroundRenderer | null = null;
  let clientBackground: ClientBackgroundRenderer | null = null;
  let htmlLayout: HtmlLayoutService | null = null;
  let owner: RuntimeController | null = null;
  let disposed = false;
  let inputDetached = false;
  let clientBackgroundDisposed = false;
  let backgroundsDisposed = false;
  let htmlLayoutDisposed = false;
  let imageInvalidatorCleared = false;
  let rendererResolverCleared = false;
  const resolverOwner = {};
  let hostDisposed = false;
  const current = options.current;
  let missingDirectory: { path: string; until: number } | null = null;
  let presentation: Promise<void> | null = null;
  const waitForPresentation = async (signal?: AbortSignal): Promise<void> => {
    if (presentation) await abortable(presentation, signal);
    signal?.throwIfAborted();
  };
  const setRedraw = (enabled: boolean, checkpoint = false): void => {
    if (disposed || !current()) return;
    if (checkpoint) missingDirectory = null;
    backgrounds?.setRedraw(enabled, checkpoint || presentation !== null);
    clientBackground?.setRedraw(enabled, checkpoint);
    if (!checkpoint) {
      if (enabled && presentation) {
        const pending = presentation;
        void pending.then(() => {
          if (!disposed && current() && options.model.redrawEnabled) backgrounds?.render();
        }).catch(() => undefined);
      }
      return;
    }
    const staged = clientBackground?.present();
    if (!staged) {
      backgrounds?.present();
      return;
    }
    const pending = staged.then(() => {
      if (presentation === pending && !disposed && current()) backgrounds?.present();
    });
    presentation = pending;
    void pending.finally(() => {
      if (presentation === pending) presentation = null;
    }).catch(() => undefined);
  };
  const resetRedraw = (enabled: boolean): void => {
    if (disposed || !current()) return;
    missingDirectory = null;
    presentation = null;
    backgrounds?.setRedraw(enabled);
    clientBackground?.resetRedraw(enabled);
  };
  let displayLineImageGeneration = 0;
  const warmingDisplayLineImages = new Map<
    string,
    { generation: number; promise: Promise<boolean> }
  >();

  const dispose = (): void => {
    if (disposed) return;
    displayLineImageGeneration += 1;
    warmingDisplayLineImages.clear();
    const errors: unknown[] = [];
    const ownsUi = owner === null || options.current();
    if (!ownsUi) {
      inputDetached = true;
    }
    if (!inputDetached && ownsUi) {
      try {
        options.inputState?.setClientBackground(null);
        inputDetached = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (!clientBackgroundDisposed) {
      try {
        clientBackground?.dispose();
        clientBackgroundDisposed = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (!backgroundsDisposed) {
      try {
        backgrounds?.dispose();
        backgroundsDisposed = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (!htmlLayoutDisposed) {
      try {
        htmlLayout?.dispose();
        htmlLayoutDisposed = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (!imageInvalidatorCleared) {
      try {
        host.setImageInvalidator(null);
        imageInvalidatorCleared = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (!rendererResolverCleared) {
      const clear = (renderer: ConsoleRenderer | null): void => {
        if (!renderer || resolverOwners.get(renderer) !== resolverOwner) return;
        renderer.setImageResolver(undefined);
        renderer.setTooltipImageResolver(undefined);
        resolverOwners.delete(renderer);
      };
      for (const renderer of [options.renderer, options.islandRenderer]) {
        try {
          clear(renderer);
        } catch (error) {
          errors.push(error);
        }
      }
      rendererResolverCleared = errors.length === 0;
    }
    if (!hostDisposed) {
      try {
        host.dispose();
        hostDisposed = true;
      } catch (error) {
        errors.push(error);
      }
    }
    if (errors.length > 0) {
      throw new AggregateError(errors, "runtime host cleanup failed");
    }
    disposed = true;
  };

  try {
    const fontsReady = abortable(host.loadFonts(options.signal), options.signal);
    void fontsReady.catch(() => undefined);
    htmlLayout = options.consoleElement
      ? new HtmlLayoutService(options.consoleElement, (name) => host.spriteLayoutDimensions(name))
      : null;
    backgrounds =
      options.backgroundCanvas && options.consoleElement && options.playfield
        ? new BackgroundRenderer(
            options.backgroundCanvas,
            options.consoleElement,
            options.playfield,
            (name, signal) => host.backgroundImage(name, signal),
          )
        : null;
    clientBackground =
      options.clientBackgroundBack &&
      options.clientBackgroundFront &&
      options.consoleElement
        ? new ClientBackgroundRenderer(
            options.clientBackgroundBack,
            options.clientBackgroundFront,
            options.consoleElement,
            host,
            options.callbacks.presentationError,
            options.callbacks.presentationRecovered,
          )
        : null;
    options.inputState?.setClientBackground(clientBackground);
    const bindResolvers = (renderer: ConsoleRenderer | null): void => {
      if (!renderer) return;
      resolverOwners.set(renderer, resolverOwner);
      renderer.setImageResolver((name) => host.spriteImage(name));
      renderer.setTooltipImageResolver((name) => host.graphicsImage(name));
    };
    bindResolvers(options.renderer);
    bindResolvers(options.islandRenderer);
    host.setImageInvalidator(() => {
      if (disposed || !current()) return;
      displayLineImageGeneration += 1;
      warmingDisplayLineImages.clear();
      options.model.physicalWrapOptions.measure?.clearImageSizes();
      options.renderer?.invalidateImages();
      options.islandRenderer?.invalidateImages();
    });

    const capabilities: HostCapabilities = {
      ...(options.callbacks.memoryUsage ? { memoryUsage: options.callbacks.memoryUsage } : {}),
      readFile: (path, signal) => abortable(host.readFile(path, signal), signal),
      createSaveHeaderReader: () => host.createSaveHeaderReader(),
      fileExists: (path, signal) => abortable(host.fileExists(path, signal), signal),
      directoryExists: async (path, signal) => {
        signal?.throwIfAborted();
        // ENUMFILES loops often probe the same absent asset folder for every character.
        if (missingDirectory?.path === path && performance.now() < missingDirectory.until) return false;
        const found = await abortable(host.directoryExists(path, signal), signal);
        missingDirectory = !found && options.provider.kind === "local" ? { path, until: performance.now() + 16 } : null;
        return found;
      },
      listFiles: (path, recursive, signal) => {
        missingDirectory = null;
        return abortable(host.listFiles(path, recursive, undefined, signal), signal);
      },
      writeFile: (path, data, signal) => {
        missingDirectory = null;
        return host.writeFile(path, data, signal);
      },
      deleteFile: (path, signal) => {
        missingDirectory = null;
        return host.deleteFile(path, signal);
      },
      displayLine: async (index, signal) => {
        const numeric = Number(index);
        if (!Number.isSafeInteger(numeric) || numeric < 0) return "";
        const measure = options.model.physicalWrapOptions.measure;
        if (measure) {
          const lines = options.model.committedLines;
          const maxRows = options.model.physicalWrapOptions.maxRows ?? 20_000;
          const first = Math.max(0, lines.length - maxRows);
          let retries = 0;
          while (true) {
            const generation = displayLineImageGeneration;
            for (const names of imageSourceBatches(lines, 128, first)) {
              await mapConcurrent(names, 8, async (name) => {
                if (signal?.aborted || disposed || !current()) return;
                if (measure.hasImageSize(name)) return;
                const imageGeneration = displayLineImageGeneration;
                let pending = warmingDisplayLineImages.get(name);
                if (!pending || pending.generation !== imageGeneration) {
                  const entry = { generation: imageGeneration, promise: Promise.resolve(false) };
                  entry.promise = host.spriteLayoutDimensions(name).then((image) => {
                    if (
                      !image || disposed || !current() ||
                      imageGeneration !== displayLineImageGeneration
                    ) return false;
                    return measure.setImageSize(name, image.width, image.height) ||
                      measure.hasImageSize(name);
                  }).catch(() => false).finally(() => {
                    if (warmingDisplayLineImages.get(name) === entry) {
                      warmingDisplayLineImages.delete(name);
                    }
                  });
                  pending = entry;
                  warmingDisplayLineImages.set(name, entry);
                }
                await abortable(pending.promise, signal);
              });
              signal?.throwIfAborted();
              if (generation !== displayLineImageGeneration || disposed || !current()) break;
            }
            signal?.throwIfAborted();
            if (disposed || !current()) return "";
            if (generation === displayLineImageGeneration) break;
            retries += 1;
            if (retries >= 3) throw new Error("sprite resources kept changing while measuring the console");
          }
        }
        signal?.throwIfAborted();
        if (disposed || !current()) return "";
        return options.model.displayLine(numeric);
      },
      htmlDisplayLine: (index) => options.model.htmlLine(Number(index)),
      htmlPopPrinting: () => current() ? options.model.popPrintingHtml() : "",
      htmlLayout: (html, operation, argument, signal, focusColor) => {
        if (!htmlLayout) throw new Error("HTML layout service is unavailable");
        return htmlLayout.layout(html, operation, argument, focusColor, signal);
      },
      outputLog: (path, hideInfo, title, version, signal) => {
        if (!owner) return Promise.reject(new Error("runtime owner is unavailable"));
        missingDirectory = null;
        return options.callbacks.outputLog(
          host,
          owner,
          path,
          hideInfo,
          title,
          version,
          signal,
        );
      },
      lineString: (pattern) => options.model.expandRule(pattern),
      clientSize: (dimension) => dimension === "width"
        ? (options.consoleElement?.clientWidth ?? 0)
        : (options.consoleElement?.clientHeight ?? 0),
      activeState: () => Boolean(
        options.consoleElement?.isConnected &&
        document.visibilityState === "visible" &&
        document.hasFocus(),
      ),
      keyState: (keyCode, triggered) => options.inputState?.keyState(keyCode, triggered) ?? 0,
      mousePosition: (dimension) => options.inputState?.mousePosition(dimension) ?? 0,
      hoveredButton: () => options.inputState?.hoveredButton() ?? "",
      textBox: (command, text) => current()
        ? options.callbacks.textBox(command, text)
        : command === "get" ? "" : 1,
      textBoxPosition: (x, y, width) => current()
        ? options.callbacks.textBoxPosition(x, y, width)
        : 1,
      fontAvailable: (name) => host.fontAvailable(name),
      spriteCreated: (name, signal) => abortable(host.spriteCreated(name), signal),
      spriteIdentity: (name, signal, animationOnly) =>
        host.spriteIdentity
          ? abortable(host.spriteIdentity(name, animationOnly), signal)
          : Promise.resolve(null),
      syncSpriteReferences: (generations) => host.syncSpriteReferences(generations),
      spriteState: (name, property, signal) =>
        abortable(host.spriteState(name, property), signal),
      audio: (command, path, value, signal) =>
        host.audio(command, path, value, signal),
      setBackgroundImage: async (name, depth, opacity, signal) => {
        if (!current()) return;
        await waitForPresentation(signal);
        await (
          backgrounds?.set(
            name,
            depth,
            opacity,
            () => current() && !signal?.aborted,
            signal,
          ) ??
          Promise.resolve()
        );
        if (!current() || signal?.aborted) return;
      },
      removeBackgroundImage: async (name, signal) => {
        if (!current()) return;
        await waitForPresentation(signal);
        if (current()) backgrounds?.remove(name);
      },
      clearBackgroundImage: async (signal) => {
        if (!current()) return;
        await waitForPresentation(signal);
        if (current()) backgrounds?.clear();
      },
      graphics: async (
        command: GraphicsCommand,
        arguments_: readonly RuntimeValue[],
        signal,
        spriteIdentity,
        selectedSpriteIdentity,
      ) => {
        if (command === "save") missingDirectory = null;
        if (!graphicsReads.has(command) && presentation) await waitForPresentation(signal);
        return host.graphics(command, arguments_, signal, spriteIdentity, selectedSpriteIdentity);
      },
      graphicsReadPixels: (id, x, y, size) => current() ? host.graphicsReadPixels(id, x, y, size) : null,
      dispose,
    };
    const adapter: RuntimeHostAdapter = {
      host,
      backgrounds,
      clientBackground,
      setRedraw,
      resetRedraw,
      htmlLayout,
      fontsReady,
      capabilities,
      setOwner: (nextOwner) => {
        owner = nextOwner;
      },
      dispose,
    };
    return adapter;
  } catch (error) {
    try {
      dispose();
    } catch (cleanupError) {
      throw new AggregateError(
        [error, cleanupError],
        "runtime host setup and cleanup failed",
      );
    }
    throw error;
  }
}

function* imageSourceBatches(
  lines: readonly ConsoleLine[],
  batchSize: number,
  startIndex: number,
): Generator<string[]> {
  const names = new Set<string>();
  const add = function* (segments: readonly ConsoleSegment[]): Generator<string[]> {
    for (const segment of segments) {
      const source = segment.image?.source;
      if (source && segment.image?.width === 0) {
        names.add(source);
        if (names.size >= batchSize) {
          yield [...names];
          names.clear();
        }
      }
      if (segment.division) for (const line of segment.division.lines) yield* add(line.segments);
    }
  };
  for (let index = startIndex; index < lines.length; index += 1) {
    yield* add(lines[index]!.segments);
  }
  if (names.size) yield [...names];
}

async function mapConcurrent<T>(
  values: readonly T[],
  concurrency: number,
  action: (value: T) => Promise<void>,
): Promise<void> {
  let index = 0;
  await Promise.all(Array.from({ length: Math.min(concurrency, values.length) }, async () => {
    while (index < values.length) {
      const value = values[index++];
      if (value !== undefined) await action(value);
    }
  }));
}
