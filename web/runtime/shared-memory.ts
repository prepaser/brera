import type { HostRequest, HostResponse } from "./protocol.js";

export type SharedMemoryElementType = "i32" | "u32" | "f64";

export interface SharedMemoryDescriptor {
  readonly handle: number;
  readonly elementType: SharedMemoryElementType;
  readonly buffer: SharedArrayBuffer;
}

export type SharedMemoryChange =
  | { readonly revision: number; readonly previousRevision: number; readonly add: SharedMemoryDescriptor }
  | { readonly revision: number; readonly previousRevision: number; readonly remove: number };

type SharedMemoryRequest = Extract<HostRequest, { kind: `sharedMemory${string}` }>;
type SharedMemoryManagement = Extract<SharedMemoryRequest, { kind: "sharedMemoryAllocate" | "sharedMemoryFree" }>;
type SharedView = Int32Array | Uint32Array | Float64Array;

interface SharedMemoryEntry extends SharedMemoryDescriptor {
  readonly view: SharedView;
}

const MAX_SHARED_MEMORY_BYTES = 256 * 1024 * 1024;
const MAX_SHARED_MEMORY_ENTRIES = 65_536;
const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const I64_MIN_NUMBER = Number(I64_MIN);
const I64_UPPER_NUMBER = Number(I64_MAX + 1n);

export class SharedMemoryStore {
  readonly #entries = new Map<number, SharedMemoryEntry>();
  readonly #maxBytes: number;
  readonly #maxEntries: number;
  #nextHandle = 1;
  #revision = 0;
  #allocatedBytes = 0;

  constructor(
    maxBytes = MAX_SHARED_MEMORY_BYTES,
    maxEntries = MAX_SHARED_MEMORY_ENTRIES,
  ) {
    if (
      !Number.isSafeInteger(maxBytes) ||
      maxBytes < 0 ||
      !Number.isSafeInteger(maxEntries) ||
      maxEntries < 1
    ) {
      throw new Error("invalid shared memory limits");
    }
    this.#maxBytes = maxBytes;
    this.#maxEntries = maxEntries;
  }

  get available(): boolean {
    return typeof SharedArrayBuffer === "function";
  }

  get revision(): number {
    return this.#revision;
  }

  get size(): number {
    return this.#entries.size;
  }

  get nextHandle(): number {
    return this.#nextHandle;
  }

  restoreNextHandle(handle: number): void {
    if (this.#entries.size || !Number.isInteger(handle) || handle < 1 || handle > 0xffff_ffff) {
      throw new Error("invalid shared memory handle state");
    }
    this.#nextHandle = handle;
  }

  descriptors(): readonly SharedMemoryDescriptor[] {
    return [...this.#entries.values()].map(({ handle, elementType, buffer }) => ({
      handle,
      elementType,
      buffer,
    }));
  }

  sync(descriptors: readonly SharedMemoryDescriptor[]): void {
    const entries = new Map<number, SharedMemoryEntry>();
    let allocatedBytes = 0;
    for (const descriptor of descriptors) {
      if (entries.has(descriptor.handle)) {
        throw new Error(`duplicate shared memory handle ${descriptor.handle}`);
      }
      if (entries.size >= this.#maxEntries) {
        throw new Error(`shared memory entry count exceeds ${this.#maxEntries}`);
      }
      const value = entry(descriptor);
      allocatedBytes += value.buffer.byteLength;
      if (!Number.isSafeInteger(allocatedBytes) || allocatedBytes > this.#maxBytes) {
        throw new Error(`shared memory allocation exceeds ${this.#maxBytes} bytes`);
      }
      entries.set(descriptor.handle, value);
    }
    this.#entries.clear();
    for (const [handle, value] of entries) this.#entries.set(handle, value);
    this.#allocatedBytes = allocatedBytes;
    this.#revision++;
  }

  applyChange(change: SharedMemoryChange): void {
    if ("add" in change) {
      const value = entry(change.add);
      const allocatedBytes = this.#allocatedBytes + value.buffer.byteLength;
      if (this.#entries.has(value.handle)) throw new Error(`duplicate shared memory handle ${value.handle}`);
      if (this.#entries.size >= this.#maxEntries) throw new Error(`shared memory entry count exceeds ${this.#maxEntries}`);
      if (!Number.isSafeInteger(allocatedBytes) || allocatedBytes > this.#maxBytes) {
        throw new Error(`shared memory allocation exceeds ${this.#maxBytes} bytes`);
      }
      this.#entries.set(value.handle, value);
      this.#allocatedBytes = allocatedBytes;
    } else {
      const removed = this.#entries.get(change.remove);
      if (!removed) throw new Error(`invalid shared memory handle ${change.remove}`);
      this.#entries.delete(change.remove);
      this.#allocatedBytes -= removed.buffer.byteLength;
    }
    this.#revision++;
  }

  clear(): void {
    this.#entries.clear();
    this.#allocatedBytes = 0;
    this.#revision++;
  }

  manage(request: SharedMemoryManagement): { response: HostResponse; undo?: () => boolean; change?: SharedMemoryChange } {
    const removed = request.kind === "sharedMemoryFree" ? this.#entries.get(request.handle) : undefined;
    const allocatedBytes = this.#allocatedBytes;
    const response = this.perform(request, true);
    if (response.type !== "integer" || !response.value) return { response };
    const revision = this.#revision;
    const handle = request.kind === "sharedMemoryFree" ? request.handle : Number(response.value);
    const added = this.#entries.get(handle);
    const change: SharedMemoryChange = removed
      ? { revision, previousRevision: revision - 1, remove: handle }
      : { revision, previousRevision: revision - 1, add: { handle, elementType: added!.elementType, buffer: added!.buffer } };
    const undo = (): boolean => {
      if (this.#revision !== revision) return false;
      if (removed) this.#entries.set(handle, removed);
      else this.#entries.delete(handle);
      this.#allocatedBytes = allocatedBytes;
      this.#revision++;
      return true;
    };
    return { response, undo, change };
  }

  perform(request: SharedMemoryRequest, allowManagement: boolean): HostResponse {
    try {
      return { type: "integer", value: this.execute(request, allowManagement) };
    } catch (error) {
      return { type: "error", message: error instanceof Error ? error.message : String(error) };
    }
  }

  private execute(request: SharedMemoryRequest, allowManagement: boolean): bigint | number {
    switch (request.kind) {
      case "sharedMemoryAvailable":
        return Number(this.available);
      case "sharedMemoryAllocate": {
        if (!allowManagement) throw new Error("async tasks cannot allocate shared memory");
        if (!this.available) throw new Error("SharedArrayBuffer is unavailable");
        if (this.#entries.size >= this.#maxEntries) {
          throw new Error(`shared memory entry count exceeds ${this.#maxEntries}`);
        }
        const elementType = parseElementType(request.elementType);
        const bytes = request.size * bytesPerElement(elementType);
        const allocatedBytes = this.#allocatedBytes + bytes;
        if (!Number.isSafeInteger(bytes) || !Number.isSafeInteger(allocatedBytes) || allocatedBytes > this.#maxBytes) {
          throw new Error(`shared memory allocation exceeds ${this.#maxBytes} bytes`);
        }
        const handle = this.allocateHandle();
        const descriptor = {
          handle,
          elementType,
          buffer: new SharedArrayBuffer(bytes),
        } satisfies SharedMemoryDescriptor;
        this.#entries.set(handle, entry(descriptor));
        this.#allocatedBytes = allocatedBytes;
        this.#revision++;
        return handle;
      }
      case "sharedMemorySize":
        return this.get(request.handle).view.length;
      case "sharedMemoryFree": {
        if (!allowManagement) throw new Error("async tasks cannot free shared memory");
        const removed = this.#entries.get(request.handle);
        if (!removed) return 0;
        this.#entries.delete(request.handle);
        this.#allocatedBytes -= removed.buffer.byteLength;
        this.#revision++;
        return 1;
      }
      case "sharedMemoryRead": {
        const { view } = this.getIndexed(request.handle, request.index);
        return read(view, request.index, request.raw);
      }
      case "sharedMemoryWrite": {
        const { view } = this.getIndexed(request.handle, request.index);
        return write(view, request.index, request.value, request.raw);
      }
      case "sharedMemoryAdd": {
        const { view } = this.getIndexed(request.handle, request.index);
        if (view instanceof Float64Array) {
          throw new Error("ASYNCMEMADD does not support f64 buffers");
        }
        const delta = integerValue(view, request.value);
        const previous = Atomics.add(view, request.index, delta);
        return view instanceof Int32Array
          ? (previous + delta) | 0
          : (previous + delta) >>> 0;
      }
      case "sharedMemoryCompareExchange": {
        const { view } = this.getIndexed(request.handle, request.index);
        if (view instanceof Float64Array) {
          throw new Error("ASYNCMEMCAS does not support f64 buffers");
        }
        return Atomics.compareExchange(
          view,
          request.index,
          integerValue(view, request.expected),
          integerValue(view, request.value),
        );
      }
    }
  }

  private get(handle: number): SharedMemoryEntry {
    const value = this.#entries.get(handle);
    if (!value) throw new Error(`shared memory handle ${handle} does not exist`);
    return value;
  }

  private getIndexed(handle: number, index: number): SharedMemoryEntry {
    const value = this.get(handle);
    if (index >= value.view.length) {
      throw new Error(`shared memory index ${index} is outside 0..${value.view.length}`);
    }
    return value;
  }

  private allocateHandle(): number {
    for (let attempts = 0; attempts < 0xffff_ffff; attempts++) {
      const handle = this.#nextHandle;
      this.#nextHandle = this.#nextHandle === 0xffff_ffff ? 1 : this.#nextHandle + 1;
      if (!this.#entries.has(handle)) return handle;
    }
    throw new Error("shared memory handle space is exhausted");
  }
}

function entry(descriptor: SharedMemoryDescriptor): SharedMemoryEntry {
  const { handle, elementType, buffer } = descriptor;
  if (!Number.isInteger(handle) || handle < 1 || handle > 0xffff_ffff) {
    throw new Error(`invalid shared memory handle ${handle}`);
  }
  if (elementType !== "i32" && elementType !== "u32" && elementType !== "f64") {
    throw new Error(`unsupported shared memory element type ${String(elementType)}`);
  }
  if (
    typeof SharedArrayBuffer !== "function" ||
    !(buffer instanceof SharedArrayBuffer)
  ) {
    throw new Error("shared memory buffer must be a SharedArrayBuffer");
  }
  if (buffer.byteLength % bytesPerElement(elementType) !== 0) {
    throw new Error(`shared memory buffer size is invalid for ${elementType}`);
  }
  return {
    handle,
    elementType,
    buffer,
    view:
      elementType === "i32"
        ? new Int32Array(buffer)
        : elementType === "u32"
          ? new Uint32Array(buffer)
          : new Float64Array(buffer),
  };
}

function parseElementType(value: string): SharedMemoryElementType {
  const type = value.trim().toLowerCase();
  if (type === "i32" || type === "u32" || type === "f64") return type;
  throw new Error(`unsupported shared memory element type ${value}`);
}

function bytesPerElement(type: SharedMemoryElementType): number {
  return type === "f64" ? Float64Array.BYTES_PER_ELEMENT : Int32Array.BYTES_PER_ELEMENT;
}

function read(view: SharedView, index: number, raw: boolean): number | bigint {
  const value =
    raw || view instanceof Float64Array ? view[index] : Atomics.load(view, index);
  return view instanceof Float64Array ? floatToI64(value ?? 0) : (value ?? 0);
}

function write(
  view: SharedView,
  index: number,
  value: bigint | number,
  raw: boolean,
): number | bigint {
  if (view instanceof Float64Array) {
    const stored = Number(value);
    view[index] = stored;
    return floatToI64(stored);
  }
  const stored = integerValue(view, value);
  if (raw) view[index] = stored;
  else Atomics.store(view, index, stored);
  return stored;
}

function floatToI64(value: number): bigint {
  if (Number.isNaN(value)) return 0n;
  if (value <= I64_MIN_NUMBER) return I64_MIN;
  if (value >= I64_UPPER_NUMBER) return I64_MAX;
  return BigInt(Math.trunc(value));
}

function integerValue(view: Int32Array | Uint32Array, value: bigint | number): number {
  const integer = BigInt(value);
  return view instanceof Int32Array
    ? Number(BigInt.asIntN(32, integer))
    : Number(BigInt.asUintN(32, integer));
}
