import type { GraphicsReadCache, HostRequest, HostResponse, RuntimeResponse } from "./protocol.js";
import type { AdaptiveTaskPool } from "./async-pool.js";
import type { RuntimeAsyncState } from "./runtime-async-state.js";
import type { SharedMemoryStore } from "./shared-memory.js";
import { abortableHostWait, abortableTimer, localClockMilliseconds } from "./runtime-helpers.js";
import { updateCheck } from "./update-check.js";
import type { HostCapabilities, RuntimeState, SaveHeaderReader } from "./runtime-types.js";

export interface RuntimeHostHooks {
  beforeExecution?(lineString: string): void;
  resolveHost?(request: HostRequest): HostResponse | undefined;
  hostExchange?(request: HostRequest, response: HostResponse): void | Promise<void>;
  beforeOutput?(event: Extract<import("./protocol.js").VmEvent, { type: "outputBatch" }>): void | Promise<void>;
  cacheGraphicsHost?(): boolean;
  useSaveFiles?(): boolean;
}

export interface RuntimeHostBridgeOptions {
  readonly host: HostCapabilities;
  readonly hooks: RuntimeHostHooks;
  readonly cacheGraphics?: () => boolean;
  readonly hostMutationTimeoutMs?: number;
  readonly isDisposed: () => boolean;
  readonly lifecycleEpoch: () => number;
  readonly state: () => RuntimeState;
  readonly setState: (state: RuntimeState) => void;
  readonly request: (request: import("./protocol.js").RuntimeRequest, graphicsRead?: GraphicsReadCache) => Promise<RuntimeResponse>;
  readonly sharedMemory: SharedMemoryStore;
  readonly taskPool: AdaptiveTaskPool;
  readonly asyncState: RuntimeAsyncState;
  readonly resumeFromResponse: (response: RuntimeResponse) => void;
  readonly failRuntime: (error: unknown, epoch: number) => void;
}

const DEFAULT_HOST_MUTATION_TIMEOUT_MS = 30_000;
const GRAPHICS_WRITES = new Set([
  "create", "createFromFile", "load", "dispose", "clear", "fillRectangle", "drawLine",
  "drawGraphics", "drawGraphicsMasked", "drawGraphicsRotated", "drawSprite", "drawText", "setColor",
]);
const HOST_REQUEST_EFFECT = {
  activeState: "ordered",
  asyncCancel: "ordered",
  asyncError: "ordered",
  asyncRelease: "ordered",
  asyncStart: "ordered",
  asyncStatus: "ordered",
  asyncWait: "read",
  audio: "ordered",
  clearBackgroundImage: "ordered",
  clientSize: "ordered",
  clock: "ordered",
  deleteFile: "ordered",
  directoryExists: "read",
  displayLine: "read",
  fileExists: "read",
  fontAvailable: "ordered",
  graphics: "ordered",
  hoveredButton: "ordered",
  htmlDisplayLine: "ordered",
  htmlLayout: "ordered",
  htmlPopPrinting: "ordered",
  keyState: "ordered",
  lineString: "ordered",
  listFiles: "read",
  memoryUsage: "ordered",
  mousePosition: "ordered",
  outputLog: "ordered",
  readDataFile: "read",
  readFile: "read",
  readGlobalData: "read",
  readSaveData: "read",
  readSaveHeader: "read",
  removeBackgroundImage: "ordered",
  setBackgroundImage: "ordered",
  sharedMemoryAdd: "ordered",
  sharedMemoryAllocate: "ordered",
  sharedMemoryAvailable: "ordered",
  sharedMemoryCompareExchange: "ordered",
  sharedMemoryFree: "ordered",
  sharedMemoryRead: "ordered",
  sharedMemorySize: "ordered",
  sharedMemoryWrite: "ordered",
  spriteCreated: "ordered",
  spriteState: "read",
  textBox: "ordered",
  textBoxPosition: "ordered",
  timePoint: "ordered",
  timer: "read",
  updateCheck: "ordered",
  writeDataFile: "ordered",
  writeFile: "ordered",
  writeSaveData: "ordered",
} satisfies Record<HostRequest["kind"], "read" | "ordered">;

function canDecodeSavePrefix(bytes: Uint8Array): boolean {
  // ESAV descriptions carry a length. Unmarked text needs the whole file for encoding detection.
  if (bytes[0] === 0x89 && bytes[1] === 0x45 && bytes[2] === 0x52 && bytes[3] === 0x41) return true;
  if (bytes[0] !== 0xef || bytes[1] !== 0xbb || bytes[2] !== 0xbf) return false;
  let lines = 0;
  for (const byte of bytes) if (byte === 10 && ++lines === 3) return true;
  return false;
}

export class RuntimeHostBridge {
  readonly #options: RuntimeHostBridgeOptions;
  readonly #host: HostCapabilities;
  readonly #hostMutationTimeoutMs: number;
  #hostMutationEpoch = 0;
  #hostMutationAbort = new AbortController();
  #hostMutationTail: Promise<void> = Promise.resolve();
  #hostMutationRevision = 0;
  #hostWaitAbort = new AbortController();
  readonly #hostCompletions = new Set<Promise<void>>();
  readonly #hostOperations = new Set<Promise<unknown>>();
  #hostDisposal: Promise<void> | null = null;
  #saveScan: SaveHeaderReader | undefined;
  #hostDisposed = false;
  #hostWait: { epoch: number; id: bigint | number; request: HostRequest } | null = null;
  #graphicsReadSeen = false;
  #graphicsReadsSinceWrite = 2;
  readonly #timePointBase = (() => {
    const now = new Date();
    return localClockMilliseconds(now) * 10_000n;
  })();
  readonly #timePointStarted = performance.now();
  #lastTimePoint = this.#timePointBase - 1n;

  constructor(options: RuntimeHostBridgeOptions) {
    this.#options = options;
    this.#host = options.host;
    this.#hostMutationTimeoutMs = options.hostMutationTimeoutMs ?? DEFAULT_HOST_MUTATION_TIMEOUT_MS;
    if (!Number.isFinite(this.#hostMutationTimeoutMs) || this.#hostMutationTimeoutMs < 0) {
      throw new Error("hostMutationTimeoutMs must be a non-negative finite number");
    }
  }

  lineString(pattern: string): string | undefined {
    return this.#host.lineString?.(pattern);
  }

  timePoint(): bigint {
    return this.#lastTimePoint;
  }

  restoreTimePoint(value: bigint): void {
    this.#lastTimePoint = value;
  }

  clearWait(): void {
    this.#hostWait = null;
  }

  setWait(epoch: number, id: bigint | number, request: HostRequest): void {
    this.#hostWait = { epoch, id, request };
    if (HOST_REQUEST_EFFECT[request.kind] === "ordered") this.#hostMutationRevision += 1;
  }

  hostWaitAllowsSelectionReplacement(): boolean {
    const request = this.#hostWait?.request;
    return request !== undefined && (
      HOST_REQUEST_EFFECT[request.kind] === "read" ||
      request.kind === "htmlLayout" ||
      request.kind === "spriteCreated" ||
      (request.kind === "graphics" && (request.command === "createFromFile" || request.command === "load"))
    );
  }

  hostMutationRevision(): number {
    return this.#hostMutationRevision;
  }

  noteCachedHostExchange(): void {
    this.#hostMutationRevision += 1;
  }

  handleHostRequest(epoch: number, id: bigint | number, request: HostRequest): void {
    if (!this.ownsWait(epoch, id)) return;
    const completion = this.completeHost(epoch, id, request, this.#hostWaitAbort.signal);
    this.#hostCompletions.add(completion);
    void completion.then(
      () => this.#hostCompletions.delete(completion),
      () => this.#hostCompletions.delete(completion),
    );
  }

  ownsWait(epoch: number, id: bigint | number): boolean {
    return (
      !this.#options.isDisposed() &&
      this.#options.state() === "waitingHost" &&
      this.#options.lifecycleEpoch() === epoch &&
      this.#hostWait?.epoch === epoch &&
      String(this.#hostWait.id) === String(id)
    );
  }

  invalidateLifecycle(): void {
    this.#saveScan = undefined;
    this.#hostWait = null;
    this.#hostWaitAbort.abort();
    this.#hostWaitAbort = new AbortController();
  }

  invalidateMutations(): void {
    this.#hostMutationEpoch += 1;
    this.#hostMutationAbort.abort();
    this.#hostMutationAbort = new AbortController();
  }

  async drainMutations(): Promise<void> {
    let timer: number | undefined;
    try {
      await Promise.race([
        this.#hostMutationTail,
        new Promise<never>((_, reject) => {
          timer = globalThis.setTimeout(() => {
            reject(new Error(`runtime host mutation did not stop within ${this.#hostMutationTimeoutMs} ms`));
          }, this.#hostMutationTimeoutMs);
        }),
      ]);
    } finally {
      if (timer !== undefined) globalThis.clearTimeout(timer);
    }
  }

  async drainWaits(): Promise<void> {
    await Promise.all(
      [...this.#hostCompletions].map((completion) => completion.catch(() => undefined)),
    );
  }

  async drainOperations(): Promise<void> {
    await Promise.all(
      [...this.#hostOperations].map((operation) => operation.catch(() => undefined)),
    );
  }

  async dispose(): Promise<void> {
    if (this.#hostDisposal) return this.waitForDisposal(this.#hostDisposal);
    if (this.#hostDisposed) return;
    const disposal = Promise.all([
      this.#hostMutationTail,
      this.drainWaits(),
      this.drainOperations(),
    ]).then(() => {
      if (this.#hostDisposed) return;
      this.#host.dispose?.();
      this.#hostDisposed = true;
    });
    this.#hostDisposal = disposal;
    void disposal.then(
      () => undefined,
      () => {
        if (this.#hostDisposal === disposal && !this.#hostDisposed) this.#hostDisposal = null;
      },
    );
    return this.waitForDisposal(disposal);
  }

  runMutation<T>(
    run: (signal: AbortSignal, ensureCurrent: () => void) => Promise<T>,
  ): Promise<T> {
    const epoch = this.#hostMutationEpoch;
    const signal = this.#hostMutationAbort.signal;
    const result = this.#hostMutationTail.catch(() => undefined).then(async () => {
      const ensureCurrent = () => {
        if (!this.ownsMutation(epoch)) throw new Error("runtime host operation cancelled");
      };
      ensureCurrent();
      return run(signal, ensureCurrent);
    });
    this.#hostMutationTail = result.then(() => undefined, () => undefined);
    return result;
  }

  private ownsMutation(epoch: number): boolean {
    return !this.#options.isDisposed() && this.#hostMutationEpoch === epoch;
  }

  private async decodeSaveHeader(file: Blob, signal: AbortSignal): Promise<RuntimeResponse> {
    const decode = (data: Uint8Array) => {
      signal.throwIfAborted();
      return this.#options.request({ type: "decodeSaveHeader", data, expectedFileType: 0 });
    };
    const prefixSize = 16 * 1024;
    // Preserve the codec's compressed size check for oversized files.
    if (file.size > prefixSize && file.size <= 64 * 1024 * 1024) {
      const bytes = new Uint8Array(await file.slice(0, prefixSize).arrayBuffer());
      if (canDecodeSavePrefix(bytes)) {
        const response = await decode(bytes);
        if (response.type !== "error") return response;
      }
    }
    signal.throwIfAborted();
    return decode(new Uint8Array(await file.arrayBuffer()));
  }

  async dispatchHostRequest(
    request: HostRequest,
    signal: AbortSignal,
  ): Promise<HostResponse> {
    if (request.kind !== "readSaveHeader" || request.scanRemaining === undefined) this.#saveScan = undefined;
    switch (request.kind) {
      case "readFile":
        if (!this.#host.readFile)
          throw new Error("readFile capability is unavailable");
        return { type: "file", data: await this.#host.readFile(request.path, signal) };
      case "listFiles":
        if (!this.#host.listFiles)
          throw new Error("listFiles capability is unavailable");
        return {
          type: "paths",
          ...(await this.#host.listFiles(request.path, request.recursive, signal)),
        };
      case "directoryExists": {
        if (this.#host.directoryExists) {
          return { type: "integer", value: Number(await this.#host.directoryExists(request.path, signal)) };
        }
        if (!this.#host.listFiles) throw new Error("listFiles capability is unavailable");
        return { type: "integer", value: Number((await this.#host.listFiles(request.path, false, signal)).found) };
      }
      case "fileExists":
        if (this.#host.fileExists) {
          return { type: "integer", value: Number(await this.#host.fileExists(request.path, signal)) };
        }
        if (!this.#host.readFile)
          throw new Error("readFile capability is unavailable");
        return {
          type: "integer",
          value: Number((await this.#host.readFile(request.path, signal)) !== null),
        };
      case "writeFile":
        if (!this.#host.writeFile)
          throw new Error("writeFile capability is unavailable");
        await this.runMutation((signal) =>
          this.#host.writeFile!(request.path, request.data, signal),
        );
        return { type: "unit" };
      case "deleteFile":
        if (!this.#host.deleteFile)
          throw new Error("deleteFile capability is unavailable");
        await this.runMutation((signal) =>
          this.#host.deleteFile!(request.path, signal),
        );
        return { type: "unit" };
      case "readSaveHeader":
      case "readSaveData":
      case "readGlobalData":
      case "readDataFile": {
        if (!this.#host.readFile) throw new Error("readFile capability is unavailable");
        let data: Blob | Uint8Array | null;
        if (request.kind === "readSaveHeader" && this.#host.createSaveHeaderReader) {
          const read = this.#saveScan ?? this.#host.createSaveHeaderReader();
          this.#saveScan = request.scanRemaining ? read : undefined;
          data = await read(request.path, signal);
        } else {
          data = await this.#host.readFile(request.path, signal);
        }
        signal.throwIfAborted();
        if (!data) return { type: "saveData", document: null };
        const response = data instanceof Uint8Array
          ? await this.#options.request({
            type: request.kind === "readSaveHeader" ? "decodeSaveHeader" : "decodeSaveDocument",
            data,
            expectedFileType: request.kind === "readGlobalData" ? 1 : request.kind === "readDataFile" ? request.fileType : 0,
          })
          : await this.decodeSaveHeader(data, signal);
        if (response.type === "error") throw new Error(response.message);
        if (response.type !== "saveDocument") throw new Error(`unexpected save codec response ${response.type}`);
        return { type: "saveData", document: response.document };
      }
      case "writeDataFile":
      case "writeSaveData": {
        if (!this.#host.writeFile) throw new Error("writeFile capability is unavailable");
        await this.runMutation(async (signal, ensureCurrent) => {
          const response = await this.#options.request({
            type: "encodeSaveDocument",
            document: request.document,
            fileType: request.kind === "writeSaveData" ? 0 : request.fileType,
            compressed: request.compressed,
            legacyText: !request.binary,
            utf8: request.utf8,
          });
          if (response.type === "error") throw new Error(response.message);
          if (response.type !== "bytes") throw new Error(`unexpected save codec response ${response.type}`);
          ensureCurrent();
          await this.#host.writeFile!(request.path, response.data, signal);
        });
        return { type: "unit" };
      }
      case "memoryUsage": {
        if (!this.#host.memoryUsage) throw new Error("GETMEMORYUSAGE is unavailable in this host");
        const value = await abortableHostWait(this.#host.memoryUsage(signal), signal);
        if (typeof value !== "bigint" || value < 0n || value > 0x7fff_ffff_ffff_ffffn) throw new Error("invalid native memory usage");
        return { type: "integer", value };
      }
      case "clock": {
        const now = new Date();
        const parts = [
          now.getFullYear().toString().padStart(4, "0"),
          (now.getMonth() + 1).toString().padStart(2, "0"),
          now.getDate().toString().padStart(2, "0"),
          now.getHours().toString().padStart(2, "0"),
          now.getMinutes().toString().padStart(2, "0"),
          now.getSeconds().toString().padStart(2, "0"),
        ];
        return {
          type: "clock",
          packed: BigInt(
            `${parts.join("")}${now.getMilliseconds().toString().padStart(3, "0")}`,
          ),
          text: `${parts.slice(0, 3).join("/")} ${parts.slice(3).join(":")}`,
          milliseconds: localClockMilliseconds(now),
        };
      }
      case "timePoint": {
        const elapsed = BigInt(
          Math.max(
            0,
            Math.trunc((performance.now() - this.#timePointStarted) * 10_000),
          ),
        );
        const candidate = this.#timePointBase + elapsed;
        this.#lastTimePoint =
          candidate > this.#lastTimePoint
            ? candidate
            : this.#lastTimePoint + 1n;
        return { type: "integer", value: this.#lastTimePoint };
      }
      case "displayLine":
        if (!this.#host.displayLine)
          throw new Error("displayLine capability is unavailable");
        return {
          type: "text",
          value: await this.#host.displayLine(request.index, signal),
        };
      case "htmlDisplayLine":
        if (!this.#host.htmlDisplayLine) {
          throw new Error("htmlDisplayLine capability is unavailable");
        }
        return {
          type: "text",
          value: this.#host.htmlDisplayLine(request.index),
        };
      case "htmlPopPrinting":
        if (!this.#host.htmlPopPrinting) {
          throw new Error("htmlPopPrinting capability is unavailable");
        }
        return { type: "text", value: this.#host.htmlPopPrinting() };
      case "htmlLayout": {
        if (!this.#host.htmlLayout)
          throw new Error("htmlLayout capability is unavailable");
        if (!["length", "lines", "substring"].includes(request.operation)) {
          throw new Error(`invalid HTML layout operation ${request.operation}`);
        }
        const result = await this.#host.htmlLayout(
          request.html,
          request.operation,
          request.argument,
          signal,
          request.focusColor,
        );
        return { type: "htmlLayout", ...result };
      }
      case "outputLog":
        if (!this.#host.outputLog)
          throw new Error("outputLog capability is unavailable");
        await this.runMutation((signal) =>
          this.#host.outputLog!(
            request.path,
            request.hideInfo,
            request.title,
            request.version,
            signal,
          ),
        );
        return { type: "unit" };
      case "lineString":
        if (!this.#host.lineString)
          throw new Error("lineString capability is unavailable");
        return { type: "text", value: this.#host.lineString(request.pattern) };
      case "clientSize":
        if (!this.#host.clientSize)
          throw new Error("clientSize capability is unavailable");
        if (request.dimension !== "width" && request.dimension !== "height") {
          throw new Error(`invalid client size dimension ${request.dimension}`);
        }
        return {
          type: "integer",
          value: this.#host.clientSize(request.dimension),
        };
      case "activeState":
        if (!this.#host.activeState)
          throw new Error("activeState capability is unavailable");
        return { type: "integer", value: Number(this.#host.activeState()) };
      case "keyState":
        if (!this.#host.keyState)
          throw new Error("keyState capability is unavailable");
        return {
          type: "integer",
          value: this.#host.keyState(request.keyCode, request.triggered),
        };
      case "mousePosition":
        if (!this.#host.mousePosition) {
          throw new Error("mousePosition capability is unavailable");
        }
        if (request.dimension !== "x" && request.dimension !== "y") {
          throw new Error(
            `invalid mouse position dimension ${request.dimension}`,
          );
        }
        return {
          type: "integer",
          value: this.#host.mousePosition(request.dimension),
        };
      case "hoveredButton":
        if (!this.#host.hoveredButton) {
          throw new Error("hoveredButton capability is unavailable");
        }
        return { type: "text", value: this.#host.hoveredButton() };
      case "textBox": {
        if (!this.#host.textBox)
          throw new Error("textBox capability is unavailable");
        const value = this.#host.textBox(request.command, request.text);
        return typeof value === "string"
          ? { type: "text", value }
          : { type: "integer", value };
      }
      case "textBoxPosition": {
        if (!this.#host.textBoxPosition) {
          throw new Error("textBoxPosition capability is unavailable");
        }
        return {
          type: "integer",
          value: this.#host.textBoxPosition(
            request.x,
            request.y,
            request.width,
          ),
        };
      }
      case "fontAvailable":
        if (!this.#host.fontAvailable)
          throw new Error("fontAvailable capability is unavailable");
        return {
          type: "integer",
          value: Number(this.#host.fontAvailable(request.name)),
        };
      case "spriteCreated":
        if (!this.#host.spriteCreated)
          throw new Error("spriteCreated capability is unavailable");
        {
          await this.#host.syncSpriteReferences?.(
            request.retainedSprites?.map(Number) ?? [],
          );
          signal.throwIfAborted();
          const created = await this.#host.spriteCreated(request.name, signal);
          signal.throwIfAborted();
          const identity = await this.#host.spriteIdentity?.(
            request.name,
            signal,
            request.animationOnly ?? false,
          );
          if (!identity) {
            return { type: "integer", value: Number(created) };
          }
          return {
            type: "spriteCreated",
            value: Number(identity.created),
            generation: identity.generation,
          };
        }
      case "spriteState":
        if (!this.#host.spriteState)
          throw new Error("spriteState capability is unavailable");
        if (!["width", "height", "x", "y"].includes(request.property)) {
          throw new Error(`invalid sprite property ${request.property}`);
        }
        return {
          type: "integer",
          value: await this.#host.spriteState(
            request.name,
            request.property as "width" | "height" | "x" | "y",
            signal,
          ),
        };
      case "timer":
        await abortableTimer(request.milliseconds, signal);
        return { type: "unit" };
      case "updateCheck":
        return this.runMutation(async (signal, ensureCurrent) => {
          const value = await updateCheck(request.url, request.version, undefined, signal);
          ensureCurrent();
          return { type: "integer", value };
        });
      case "audio": {
        if (!this.#host.audio)
          throw new Error("audio capability is unavailable");
        return this.runMutation(async (signal, ensureCurrent) => {
          const value = await this.#host.audio!(
            request.command,
            request.path,
            request.value,
            signal,
          );
          ensureCurrent();
          return value === undefined
            ? { type: "unit" }
            : { type: "integer", value };
        });
      }
      case "setBackgroundImage":
        if (!this.#host.setBackgroundImage) {
          throw new Error("setBackgroundImage capability is unavailable");
        }
        return this.runMutation(async (signal, ensureCurrent) => {
          await this.#host.setBackgroundImage!(
            request.name,
            request.depth,
            request.opacity,
            signal,
          );
          ensureCurrent();
          return { type: "unit" };
        });
      case "removeBackgroundImage":
        if (!this.#host.removeBackgroundImage) {
          throw new Error("removeBackgroundImage capability is unavailable");
        }
        return this.runMutation(async (signal, ensureCurrent) => {
          ensureCurrent();
          await this.#host.removeBackgroundImage!(request.name, signal);
          ensureCurrent();
          return { type: "unit" };
        });
      case "clearBackgroundImage":
        if (!this.#host.clearBackgroundImage) {
          throw new Error("clearBackgroundImage capability is unavailable");
        }
        return this.runMutation(async (signal, ensureCurrent) => {
          ensureCurrent();
          await this.#host.clearBackgroundImage!(signal);
          ensureCurrent();
          return { type: "unit" };
        });
      case "graphics":
        if (!this.#host.graphics)
          throw new Error("graphics capability is unavailable");
        {
          const value = await this.runMutation(
            async (signal, ensureCurrent) => {
              await this.#host.syncSpriteReferences?.(
                request.retainedSprites?.map(Number) ?? [],
              );
              ensureCurrent();
              const result = await this.#host.graphics!(
                request.command,
                request.arguments,
                signal,
                request.spriteIdentity === undefined
                  ? undefined
                  : Number(request.spriteIdentity),
                request.selectedSpriteIdentity === undefined
                  ? undefined
                  : Number(request.selectedSpriteIdentity),
              );
              ensureCurrent();
              return result;
            },
          );
          if (typeof value === "string") return { type: "text", value };
          if (typeof value === "number") return { type: "integer", value };
          return { type: "integers", values: [...value] };
        }
      case "asyncStart": {
        return {
          type: "integer",
          value: await this.#options.asyncState.startManagedTask(
            request.function,
            request.arguments,
          ),
        };
      }
      case "asyncStatus":
        return {
          type: "integer",
          value: this.#options.asyncState.status(request.handle),
        };
      case "asyncWait": {
        const task = await this.#options.asyncState.wait(request.handle, request.timeoutMs, signal);
        return {
          type: "asyncTask",
          ...task,
        };
      }
      case "asyncCancel": {
        return { type: "integer", value: Number(this.#options.asyncState.cancel(request.handle)) };
      }
      case "asyncRelease":
        return { type: "integer", value: Number(this.#options.asyncState.release(request.handle)) };
      case "asyncError":
        return {
          type: "text",
          value: this.#options.asyncState.error(request.handle),
        };
      case "sharedMemoryAllocate":
      case "sharedMemoryFree": {
        const { response, undo, change } = this.#options.sharedMemory.manage(request);
        if (!undo) return response;
        try {
          await this.#options.taskPool.refreshSharedMemory(request.kind === "sharedMemoryFree", change);
          return response;
        } catch (error) {
          if (undo()) await this.#options.taskPool.refreshSharedMemory(true).catch(() => undefined);
          return {
            type: "error",
            message: error instanceof Error ? error.message : String(error),
          };
        }
      }
      case "sharedMemoryAvailable":
      case "sharedMemorySize":
      case "sharedMemoryRead":
      case "sharedMemoryWrite":
      case "sharedMemoryAdd":
      case "sharedMemoryCompareExchange":
        return this.#options.sharedMemory.perform(request, false);
    }
  }


  private async completeHost(
    epoch: number,
    id: bigint | number,
    request: HostRequest,
    signal: AbortSignal,
  ): Promise<void> {
    if (request.kind === "graphics" && GRAPHICS_WRITES.has(request.command) && this.#graphicsReadSeen) {
      this.#graphicsReadsSinceWrite = 0;
    }
    let result: HostResponse;
    let resolvedByHook = false;
    try {
      const resolved = this.#options.hooks.resolveHost?.(request);
      if (resolved !== undefined) {
        result = resolved;
        resolvedByHook = true;
        if (request.kind === "timePoint" && result.type === "integer") {
          const value = BigInt(result.value);
          if (value > this.#lastTimePoint) this.#lastTimePoint = value;
        }
      } else {
        const operation = this.dispatchHostRequest(request, signal);
        this.#hostOperations.add(operation);
        void operation.then(
          () => this.#hostOperations.delete(operation),
          () => this.#hostOperations.delete(operation),
        );
        result = await abortableHostWait(operation, signal);
      }
    } catch (error) {
      result = {
        type: "error",
        message: error instanceof Error ? error.message : String(error),
      };
    }
    if (!this.ownsWait(epoch, id)) return;
    try {
      const exchange = this.#options.hooks.hostExchange?.(request, result);
      if (exchange) await abortableHostWait(exchange, signal);
    } catch (error) {
      if (!signal.aborted) console.error("runtime host exchange callback failed", error);
    }
    if (!this.ownsWait(epoch, id)) return;
    this.#options.setState("running");
    try {
      let graphicsRead: GraphicsReadCache | undefined;
      if (this.#options.cacheGraphics?.() && !resolvedByHook && request.kind === "graphics" && request.command === "getColor" &&
          !request.retainedSprites?.length &&
          result.type === "integer" && Number(result.value) >= 0 && this.#host.graphicsReadPixels) {
        const args = request.arguments.map((argument) => argument.type === "int" ? Number(argument.value) : 0);
        const [buffer, x, y] = args;
        if (buffer !== undefined && x !== undefined && y !== undefined &&
            Number.isSafeInteger(buffer) && Number.isSafeInteger(x) && Number.isSafeInteger(y)) {
          const size = this.#graphicsReadsSinceWrite < 2 ? 32 : 256;
          try { graphicsRead = this.#host.graphicsReadPixels(buffer, x, y, size) ?? undefined; } catch {}
          if (graphicsRead) {
            this.#graphicsReadSeen = true;
            this.#graphicsReadsSinceWrite = Math.min(this.#graphicsReadsSinceWrite + 1, 2);
          }
        }
      }
      const response = await this.#options.request({ type: "hostResponse", id, response: result }, graphicsRead);
      if (
        epoch !== this.#options.lifecycleEpoch() ||
        this.#options.state() !== "running"
      ) return;
      this.#hostWait = null;
      this.#options.resumeFromResponse(response);
    } catch (error) {
      this.#options.failRuntime(error, epoch);
    }
  }

  private async waitForDisposal(disposal: Promise<void>): Promise<void> {
    await this.drainMutations();
    await this.drainOperationsWithinTimeout();
    await disposal;
  }

  private async drainOperationsWithinTimeout(): Promise<void> {
    let timer: number | undefined;
    try {
      await Promise.race([
        this.drainOperations(),
        new Promise<never>((_, reject) => {
          timer = globalThis.setTimeout(() => {
            reject(new Error(`runtime host operation did not stop within ${this.#hostMutationTimeoutMs} ms`));
          }, this.#hostMutationTimeoutMs);
        }),
      ]);
    } finally {
      if (timer !== undefined) globalThis.clearTimeout(timer);
    }
  }
}
