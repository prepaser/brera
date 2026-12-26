/// <reference lib="webworker" />

import init, { Runtime } from "@brera/wasm";

import {
  PROTOCOL_VERSION,
  type RuntimePacket,
  type RuntimeResponse,
  type HostRequest,
  type HostResponse,
  type GraphicsReadCache,
  type WorkerMessage,
  assertResponse,
  assertWorkerMessage,
  decodePacket,
  encodePacket,
  hasIsolatedSurrogate,
} from "./protocol.js";
import {
  SharedMemoryStore,
  type SharedMemoryChange,
  type SharedMemoryDescriptor,
} from "./shared-memory.js";
import { CompileSourceReader, takePacketBuffer } from "./compile-source-transfer.js";
import { Sha256, digestHex } from "./sha256.js";

const scope = self as DedicatedWorkerGlobalScope;
let activeRequest = 0;
let activeCompileSources: Array<string | null> | null = null;
const MAX_BOOTSTRAP_WASM_BYTES = 64 * 1024 * 1024;
const MAX_TASK_HOST_RESPONSES = 64;
const MAX_GRAPHICS_HOST_RESPONSES = 256;
let removeBootstrapListener: (() => void) | null = null;
let bootTerminated = false;
Object.assign(globalThis, {
  __breraCompileProgress(
    phase: string,
    completed: number,
    total: number,
    retainedSourceBytes: bigint,
    instructionCount: number,
  ): void {
    if (activeRequest < 1) return;
    scope.postMessage({
      type: "compileProgress",
      id: activeRequest,
      phase,
      completed,
      total,
      retainedSourceBytes,
      instructionCount,
    } satisfies CompileProgressMessage);
  },
  __breraReadCompileSource(index: number, finalPass: boolean): string {
    const sources = activeCompileSources;
    if (!sources) throw new Error("compile source session is unavailable");
    const source = sources[index];
    if (typeof source !== "string") {
      throw new Error(`compile source ${index} is unavailable`);
    }
    if (finalPass) sources[index] = null;
    return source;
  },
});
if (scope.location.hash === "#fingerprint") {
  const hash = new Sha256();
  scope.onmessage = (event: MessageEvent<Uint8Array | "flush" | "digest">) => {
    if (event.data === "flush") scope.postMessage(true);
    else if (event.data === "digest") scope.postMessage(digestHex(hash.digest()));
    else hash.update(event.data);
  };
} else void boot().catch((error: unknown) => {
  console.error(error);
  scope.postMessage({
    type: "workerFailure",
    message: error instanceof Error ? error.message : String(error),
  });
});

async function boot(): Promise<void> {
  const bootstrap = await requestBootstrap();
  let wasmExports: Awaited<ReturnType<typeof init>>;
  try {
    const wasm = await decodeBootstrapWasm(bootstrap);
    if (bootTerminated) {
      removeBootstrapListener?.();
      removeBootstrapListener = null;
      return;
    }
    wasmExports = await init({ module_or_path: wasm });
  } catch (error) {
    removeBootstrapListener?.();
    removeBootstrapListener = null;
    if (bootTerminated) return;
    throw error;
  }
  if (bootTerminated) {
    removeBootstrapListener?.();
    removeBootstrapListener = null;
    return;
  }
  removeBootstrapListener?.();
  removeBootstrapListener = null;
  const runtime = new Runtime();
  let compatibilityTimer: number | undefined;
  let cacheHit = false;
  function prepareCompatibility(): void {
    compatibilityTimer = undefined;
    if (activeRequest) return;
    const until = performance.now() + 4;
    do {
      if (runtime.prepare_compatibility_step()) return;
    } while (performance.now() < until);
    compatibilityTimer = scope.setTimeout(prepareCompatibility, 0);
  }

  function scheduleCompatibility(response: RuntimeResponse): void {
    if (response.type === "loaded") cacheHit = response.cacheHit;
    const idle = response.type === "event" && response.event.type === "needInput" && response.event.timeoutMs === null;
    // Cache writes return bytes. Let the writer finish before using the same worker.
    const resume = compatibilityTimer !== undefined && response.type === "bytes";
    if (compatibilityTimer !== undefined) scope.clearTimeout(compatibilityTimer);
    compatibilityTimer = idle || resume ? scope.setTimeout(prepareCompatibility, cacheHit && idle ? 250 : 1_250) : undefined;
  }

  const sharedMemory = new SharedMemoryStore();
  let sharedMemoryRevision = -1;
  let graphicsRead: GraphicsReadCache | null = null;
  let sourceReader: CompileSourceReader | null = null;
  let requestTail = Promise.resolve();
  const ready = assertResponse(decodePacket<unknown>(runtime.ready()));
  if (ready.type !== "ready" || ready.protocol !== PROTOCOL_VERSION) {
    throw new Error(`Brera protocol mismatch: expected ${PROTOCOL_VERSION}`);
  }

  scope.onmessage = (event: MessageEvent<unknown>) => {
    if (isBootstrapMessage(event.data)) {
      void bootFailure(new Error("duplicate worker bootstrap"));
      return;
    }
    if (isCompileCancelMessage(event.data)) {
      if (event.data.id === activeRequest && (sourceReader || activeCompileSources)) {
        if (sourceReader) {
          sourceReader.close(new Error("compile aborted"));
        } else {
          try {
            dispatch(runtime, encodePacket({ protocol: PROTOCOL_VERSION,
              request: { type: "compileAbort" } } satisfies RuntimePacket));
          } catch {
            // The pending compile will report the original failure.
          }
        }
      }
      return;
    }
    if (sourceReader?.receive(event.data)) return;
    requestTail = requestTail.then(() => handleMessage(event.data)).catch((error: unknown) => {
      console.error(error);
      scope.postMessage({ type: "workerFailure", message: error instanceof Error ? error.message : String(error) });
    });
  };

  async function handleMessage(value: unknown): Promise<void> {
    let id = 0;
    let measured = false;
    try {
      if (isSharedMemorySync(value)) {
        try {
          sharedMemory.sync(value.entries);
          sharedMemoryRevision = value.revision;
          scope.postMessage({
            type: "sharedMemorySynced",
            revision: value.revision,
          });
        } catch (error) {
          scope.postMessage({
            type: "sharedMemorySynced",
            revision: value.revision,
            error: error instanceof Error ? error.message : String(error),
          });
        }
        return;
      }
      if (isSharedMemoryChange(value)) {
        const { change } = value;
        try {
          if (change.previousRevision !== sharedMemoryRevision || change.revision !== sharedMemoryRevision + 1) {
            throw new Error("shared memory revision mismatch");
          }
          sharedMemory.applyChange(change);
          sharedMemoryRevision = change.revision;
          scope.postMessage({ type: "sharedMemorySynced", revision: change.revision });
        } catch (error) {
          scope.postMessage({ type: "sharedMemorySynced", revision: change.revision,
            error: error instanceof Error ? error.message : String(error) });
        }
        return;
      }
      if (
        typeof value === "object" &&
        value !== null &&
        "id" in value &&
        Number.isSafeInteger(value.id) &&
        Number(value.id) > 0
      ) {
        id = Number(value.id);
      }
      const message = assertWorkerMessage(value);
      id = message.id;
      const { packet } = message;
      const request = message.cacheGraphics ? decodePacket<RuntimePacket>(new Uint8Array(packet)).request : null;
      if (!request || (request.type !== "run" && request.type !== "hostResponse")) {
        graphicsRead = null;
      } else if (message.graphicsRead && request.type === "hostResponse") {
        graphicsRead = message.graphicsRead;
      }
      activeCompileSources = message.compileSources?.map((source) => source) ?? null;
      if (value && typeof value === "object" && "compileSourceCount" in value) {
        const count = value.compileSourceCount;
        const { request } = decodePacket<RuntimePacket>(new Uint8Array(packet));
        if (!Number.isSafeInteger(count) || Number(count) < 0
          || (request.type !== "loadStreamed" && request.type !== "reloadStreamed")
          || request.sources.length !== count || activeCompileSources !== null) {
          throw new Error("invalid streamed compile source count");
        }
        sourceReader = new CompileSourceReader(id, Number(count), (request) => scope.postMessage(request));
      }
      activeRequest = id;
      const graphicsBudget = request?.type === "run" && request.budget > 1 && graphicsRead
        ? Math.floor(request.budget / 2) : 0;
      let remainingGraphicsBudget = graphicsBudget;
      measured = message.measureArtifact === true;
      if (measured) runtime.set_artifact_timing(true);
      const execute = (packet: Uint8Array) => message.saveFiles ? runtime.dispatch_files(packet) : runtime.dispatch(packet);
      let encodedResponse = graphicsBudget && request?.type === "run"
        ? execute(encodePacket({ protocol: PROTOCOL_VERSION,
          request: { type: "run", budget: request.budget - graphicsBudget } } satisfies RuntimePacket))
        : execute(new Uint8Array(packet));
      const timing = measured ? runtime.take_artifact_timing() : undefined;
      let response = assertResponse(decodePacket<unknown>(encodedResponse));
      const graphicsExchanges: [HostRequest, HostResponse][] = [];
      const graphicsStarted = graphicsBudget ? performance.now() : 0;
      if (request?.type === "run" && request.budget > 1 && graphicsRead) {
        while (remainingGraphicsBudget > 0 && graphicsExchanges.length < MAX_GRAPHICS_HOST_RESPONSES &&
            performance.now() - graphicsStarted < 8) {
          if (response.type !== "event") break;
          if (response.event.type === "yield" && graphicsExchanges.length) {
            const budget = Math.min(64, remainingGraphicsBudget);
            remainingGraphicsBudget -= budget;
            encodedResponse = execute(encodePacket({ protocol: PROTOCOL_VERSION,
              request: { type: "run", budget } } satisfies RuntimePacket));
            response = assertResponse(decodePacket<unknown>(encodedResponse));
            continue;
          }
          if (response.event.type !== "hostRequest") break;
          const hostResponse = cachedGraphicsResponse(graphicsRead, response.event.request);
          if (!hostResponse) {
            graphicsRead = null;
            break;
          }
          graphicsExchanges.push([response.event.request, hostResponse]);
          remainingGraphicsBudget -= 1;
          encodedResponse = execute(encodePacket({ protocol: PROTOCOL_VERSION,
            request: { type: "hostResponse", id: response.event.id, response: hostResponse } } satisfies RuntimePacket));
          response = assertResponse(decodePacket<unknown>(encodedResponse));
        }
      }
      if (response.type === "event" && response.event.type === "hostRequest") {
        if (graphicsRead && graphicsExchanges.length && cachedGraphicsResponse(graphicsRead, response.event.request)) {
          response = { type: "event", event: { type: "yield" } };
          encodedResponse = encodePacket(response);
        } else {
          graphicsRead = null;
        }
      }
      let taskHostResponses = 0;
      while (response.type === "taskHostRequest" || response.type === "compileSource") {
        if (response.type === "compileSource") {
          const text = sourceReader
            ? await sourceReader.read(response.index)
            : activeCompileSources?.[response.index];
          if (typeof text !== "string") throw new Error("compile source session is unavailable");
          encodedResponse = hasIsolatedSurrogate(text)
            ? runtime.dispatch(encodePacket({ protocol: PROTOCOL_VERSION,
              request: { type: "compileSource", index: response.index, text } } satisfies RuntimePacket))
            : runtime.compile_source(response.index, text);
          response = assertResponse(decodePacket<unknown>(encodedResponse));
          continue;
        }
        if (taskHostResponses === MAX_TASK_HOST_RESPONSES) {
          encodedResponse = encodePacket({ type: "taskEvent", state: "running", value: null, fault: null } satisfies RuntimeResponse);
          break;
        }
        taskHostResponses += 1;
        const hostResponse = isSharedMemoryRequest(response.request)
          ? sharedMemory.perform(response.request, false)
          : { type: "error" as const, message: "async task host request is forbidden" };
        encodedResponse = runtime.dispatch(
          encodePacket({
            protocol: PROTOCOL_VERSION,
            request: {
              type: "taskHostResponse",
              id: response.id,
              response: hostResponse,
            },
          } satisfies RuntimePacket),
        );
        response = assertResponse(decodePacket<unknown>(encodedResponse));
      }
      scheduleCompatibility(response);
      const transfer = takePacketBuffer(encodedResponse);
      scope.postMessage({ id, packet: transfer,
        ...(response.type === "loaded" || response.type === "reloadPrepared" ? { compileMemory: wasmExports.memory.buffer.byteLength } : {}),
        ...(timing?.length === 4 ? { artifactTiming: timing } : {}),
        ...(graphicsExchanges.length ? { graphicsExchanges } : {}) } satisfies WorkerMessage, [transfer]);
    } catch (error) {
      if (id < 1) return;
      if (sourceReader || activeCompileSources) {
        try { dispatch(runtime, encodePacket({ protocol: PROTOCOL_VERSION,
          request: { type: "compileAbort" } } satisfies RuntimePacket)); } catch {}
      }
      console.error(error);
      const response: RuntimeResponse = {
        type: "error",
        message: error instanceof Error ? error.message : String(error),
      };
      const packet = encodePacket(response);
      const transfer = takePacketBuffer(packet);
      scope.postMessage({ id, packet: transfer } satisfies WorkerMessage, [transfer]);
    } finally {
      if (measured) runtime.set_artifact_timing(false);
      sourceReader?.close();
      sourceReader = null;
      activeCompileSources = null;
      activeRequest = 0;
    }
  }

  scope.postMessage({ type: "workerReady", protocol: PROTOCOL_VERSION });
}

async function requestBootstrap(): Promise<ArrayBuffer> {
  return new Promise<ArrayBuffer>((resolve, reject) => {
    let settled = false;
    const onMessage = (event: MessageEvent<unknown>) => {
      if (!isBootstrapMessage(event.data)) return;
      if (settled) {
        bootFailure(new Error("duplicate worker bootstrap"));
        return;
      }
      settled = true;
      const value = event.data;
      if (
        value.type !== "workerBootstrap" ||
        value.protocol !== PROTOCOL_VERSION ||
        !(value.wasm instanceof ArrayBuffer) ||
        value.wasm.byteLength === 0 ||
        value.wasm.byteLength > MAX_BOOTSTRAP_WASM_BYTES
      ) {
        scope.removeEventListener("message", onMessage);
        removeBootstrapListener = null;
        reject(new Error("invalid worker bootstrap"));
        return;
      }
      removeBootstrapListener = () => scope.removeEventListener("message", onMessage);
      resolve(value.wasm);
    };
    scope.addEventListener("message", onMessage);
    scope.postMessage({ type: "workerBootstrapRequest", protocol: PROTOCOL_VERSION });
  });
}

async function decodeBootstrapWasm(data: ArrayBuffer): Promise<Uint8Array> {
  const input = new Uint8Array(data);
  if (input[0] !== 0x1f || input[1] !== 0x8b) return input;
  if (typeof DecompressionStream !== "function") {
    throw new Error("gzip WASM bootstrap is unsupported by this browser");
  }

  const reader = new Blob([data]).stream().pipeThrough(new DecompressionStream("gzip")).getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!(value instanceof Uint8Array)) throw new Error("invalid decompressed WASM chunk");
      if (value.byteLength > MAX_BOOTSTRAP_WASM_BYTES - total) {
        await reader.cancel().catch(() => undefined);
        throw new Error("decompressed WASM bootstrap exceeds the size limit");
      }
      total += value.byteLength;
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel(error).catch(() => undefined);
    throw error;
  } finally {
    reader.releaseLock();
  }

  const output = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}

function isBootstrapMessage(value: unknown): value is {
  readonly type: "workerBootstrap";
  readonly protocol: number;
  readonly wasm?: ArrayBuffer;
} {
  return typeof value === "object" && value !== null && "type" in value && value.type === "workerBootstrap";
}

function bootFailure(error: Error): void {
  if (bootTerminated) return;
  bootTerminated = true;
  console.error(error);
  scope.postMessage({ type: "workerFailure", message: error.message });
}

interface CompileProgressMessage {
  readonly type: "compileProgress";
  readonly id: number;
  readonly phase: string;
  readonly completed: number;
  readonly total: number;
  readonly retainedSourceBytes: bigint;
  readonly instructionCount: number;
}

function dispatch(runtime: Runtime, packet: Uint8Array): RuntimeResponse {
  return assertResponse(decodePacket<unknown>(runtime.dispatch(packet)));
}

function cachedGraphicsResponse(cache: GraphicsReadCache, request: HostRequest): HostResponse | null {
  if (request.kind !== "graphics" || request.retainedSprites?.length) return null;
  const integer = (index: number): number | null => {
    const value = request.arguments[index];
    if (value?.type !== "int") return null;
    const number = Number(value.value);
    return Number.isSafeInteger(number) ? number : null;
  };
  if (integer(0) !== cache.id) return null;
  if (request.command === "created" && request.arguments.length === 1) return { type: "integer", value: 1 };
  if (request.command !== "getColor" || request.arguments.length !== 3) return null;
  const x = integer(1);
  const y = integer(2);
  if (x === null || y === null || x < cache.x || y < cache.y ||
      x >= cache.x + cache.width || y >= cache.y + cache.height) return null;
  const data = new Uint8Array(cache.data);
  const offset = ((y - cache.y) * cache.width + x - cache.x) * 4;
  const value = (data[offset + 3]! * 0x1000000 + data[offset]! * 0x10000 +
    data[offset + 1]! * 0x100 + data[offset + 2]!) >>> 0;
  return { type: "integer", value };
}

function isSharedMemoryRequest(
  request: import("./protocol.js").HostRequest,
): request is Extract<import("./protocol.js").HostRequest, { kind: `sharedMemory${string}` }> {
  return request.kind.startsWith("sharedMemory");
}

function isSharedMemorySync(
  value: unknown,
): value is {
  type: "sharedMemorySync";
  revision: number;
  entries: readonly SharedMemoryDescriptor[];
} {
  return (
    typeof value === "object" &&
    value !== null &&
    "type" in value &&
    value.type === "sharedMemorySync" &&
    "revision" in value &&
    Number.isSafeInteger(value.revision) &&
    "entries" in value &&
    Array.isArray(value.entries)
  );
}

function isSharedMemoryChange(value: unknown): value is { type: "sharedMemoryChange"; change: SharedMemoryChange } {
  if (typeof value !== "object" || value === null || !("type" in value) || value.type !== "sharedMemoryChange" ||
    !("change" in value) || typeof value.change !== "object" || value.change === null) return false;
  const change = value.change;
  return "revision" in change && Number.isSafeInteger(change.revision) &&
    "previousRevision" in change && Number.isSafeInteger(change.previousRevision) &&
    (("add" in change && typeof change.add === "object" && change.add !== null) ||
      ("remove" in change && Number.isSafeInteger(change.remove)));
}

function isCompileCancelMessage(value: unknown): value is { type: "compileCancel"; protocol: number; id: number } {
  return typeof value === "object" && value !== null && "type" in value
    && value.type === "compileCancel" && "protocol" in value
    && value.protocol === PROTOCOL_VERSION && "id" in value
    && Number.isSafeInteger(value.id) && Number(value.id) > 0;
}
