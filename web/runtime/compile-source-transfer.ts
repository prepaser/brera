export const COMPILE_SOURCE_CHUNK_BYTES = 4 * 1024 * 1024;
export const MAX_COMPILE_SOURCE_BYTES = 512 * 1024 * 1024;

export { takePacketBuffer } from "./packet-buffer.js";

export async function hashSourceChunk(data: ArrayBuffer): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export interface CompileSourceRequest {
  readonly type: "compileSourceRequest";
  readonly id: number;
  readonly index: number;
  readonly offset: number;
}

export interface CompileSourceChunk {
  readonly type: "compileSourceChunk";
  readonly id: number;
  readonly index: number;
  readonly offset: number;
  readonly codeUnits: number;
  readonly data: ArrayBuffer;
}

export interface CompileSourceBatch {
  readonly type: "compileSourceBatch";
  readonly id: number;
  readonly chunks: readonly (CompileSourceChunk & { readonly checksum: string })[];
}

export type CompileSourceReadAheadChunk = CompileSourceChunk & { readonly checksum: string };

export class CompileSourceReader {
  #pending: {
    resolve: (chunk: unknown) => void;
    reject: (error: Error) => void;
  } | null = null;
  #reading = false;
  #closed: Error | null = null;
  readonly #lengths = new Map<number, number>();
  #totalBytes = 0;

  constructor(
    readonly id: number,
    readonly count: number,
    readonly send: (request: CompileSourceRequest) => void,
  ) {
    if (!Number.isSafeInteger(id) || id <= 0 || !Number.isSafeInteger(count) || count < 0) {
      throw new Error("invalid compile source session");
    }
  }

  receive(message: unknown): boolean {
    if (!message || typeof message !== "object" || !("type" in message)
      || (message.type !== "compileSourceChunk"
        && message.type !== "compileSourceBatch"
        && message.type !== "compileSourceError")) return false;
    const pending = this.#pending;
    if (!("id" in message) || message.id !== this.id || !pending) return true;
    this.#pending = null;
    if (message.type === "compileSourceError") {
      pending.reject(new Error("message" in message && typeof message.message === "string"
        ? message.message : "compile source transfer failed"));
    } else pending.resolve(message);
    return true;
  }

  async read(index: number): Promise<string> {
    if (this.#closed) throw this.#closed;
    if (this.#reading) throw new Error("compile source read is already pending");
    if (!Number.isSafeInteger(index) || index < 0 || index >= this.count) {
      throw new Error("compile source index is out of bounds");
    }
    this.#reading = true;
    try {
      const parts: string[] = [];
      let offset = 0;
      let total = 0;
      try {
        do {
          if (this.#closed) throw this.#closed;
          const request: CompileSourceRequest = { type: "compileSourceRequest", id: this.id, index, offset };
          const cached = this.takePrefetch(index, offset);
          const message = cached ?? await new Promise<unknown>((resolve, reject) => {
            this.#pending = { resolve, reject };
            try { this.send(request); } catch (error) {
              this.#pending = null;
              reject(error);
            }
          });
          if (this.#closed) throw this.#closed;
          const chunks = cached ? [cached] : await this.validateResponse(message, request);
          if (this.#closed) throw this.#closed;
          for (const [chunkIndex, chunk] of chunks.entries()) {
            const bytes = chunk.codeUnits * 2;
            this.recordLength(chunk.index, bytes);
            if (chunkIndex === 0) {
              total = bytes;
            } else if (chunk.index === index) {
              throw new Error("compile source batch contains duplicate source");
            }
            if (chunk.index === index && chunk.offset === offset) {
              const decoded = decodeSourceChunk(chunk, request);
              parts.push(decoded.text);
              offset += decoded.bytes;
            } else if (chunk.offset === 0 && chunk.index !== index) {
              this.#prefetch.set(chunk.index, chunk);
            }
          }
        } while (offset < total);
      } catch (error) {
        this.#prefetch.clear();
        throw error;
      }
      return parts.join("");
    } finally {
      this.#reading = false;
    }
  }

  private takePrefetch(index: number, offset: number): CompileSourceReadAheadChunk | null {
    if (offset !== 0) return null;
    const cached = this.#prefetch.get(index);
    const next = this.#prefetch.keys().next().value;
    if (cached && next === index) {
      this.#prefetch.delete(index);
      return cached;
    }
    this.#prefetch.clear();
    return null;
  }

  #prefetch = new Map<number, CompileSourceReadAheadChunk>();

  private async validateResponse(
    value: unknown,
    request: CompileSourceRequest,
  ): Promise<readonly CompileSourceReadAheadChunk[]> {
    if (isCompileSourceBatch(value)) {
      if (value.id !== this.id || value.chunks.length < 1 || value.chunks.length > 32) {
        throw new Error("invalid compile source batch");
      }
      const chunks: CompileSourceReadAheadChunk[] = [];
      let totalBytes = 0;
      let previousIndex = request.index - 1;
      for (const valueChunk of value.chunks) {
        const chunkRequest = {
          ...request,
          index: valueChunk.index,
          offset: valueChunk.offset,
        };
        if (valueChunk.index < 0 || valueChunk.index >= this.count
          || valueChunk.offset !== 0 || valueChunk.index !== previousIndex + 1) {
          throw new Error("compile source batch is not contiguous");
        }
        const chunk = validateSourceChunk(valueChunk, chunkRequest);
        totalBytes += chunk.data.byteLength;
        if (totalBytes > COMPILE_SOURCE_CHUNK_BYTES) {
          throw new Error("compile source batch exceeds size limit");
        }
        if (typeof valueChunk.checksum !== "string"
          || valueChunk.checksum !== await hashSourceChunk(chunk.data)) {
          throw new Error("compile source chunk checksum mismatch");
        }
        chunks.push(valueChunk);
        previousIndex = valueChunk.index;
      }
      if (chunks[0]!.index !== request.index || chunks[0]!.offset !== request.offset) {
        throw new Error("compile source batch does not contain the requested chunk");
      }
      return chunks;
    }
    const chunk = validateSourceChunk(value, request);
    if (!isRecordWithChecksum(value)
      || value.checksum !== await hashSourceChunk(chunk.data)) {
      throw new Error("compile source chunk checksum mismatch");
    }
    return [value];
  }

  private recordLength(index: number, bytes: number): void {
    const previous = this.#lengths.get(index);
    if (previous !== undefined) {
      if (previous !== bytes) throw new Error("compile source length changed");
      return;
    }
    if (this.#totalBytes + bytes > MAX_COMPILE_SOURCE_BYTES) {
      throw new Error("compile sources exceed byte limit");
    }
    this.#totalBytes += bytes;
    this.#lengths.set(index, bytes);
  }

  close(error = new Error("compile source reader is closed")): void {
    this.#closed = error;
    this.#pending?.reject(error);
    this.#pending = null;
    this.#lengths.clear();
    this.#prefetch.clear();
  }
}

function isRecordWithChecksum(value: unknown): value is CompileSourceReadAheadChunk {
  return Boolean(value && typeof value === "object" && "checksum" in value
    && typeof value.checksum === "string");
}

function isCompileSourceBatch(value: unknown): value is CompileSourceBatch {
  return Boolean(value && typeof value === "object" && "type" in value
    && value.type === "compileSourceBatch" && "id" in value
    && Number.isSafeInteger(value.id) && "chunks" in value && Array.isArray(value.chunks));
}

export function isCompileSourceRequest(value: unknown): value is CompileSourceRequest {
  if (!value || typeof value !== "object") return false;
  const request = value as Partial<CompileSourceRequest>;
  return request.type === "compileSourceRequest"
    && Number.isSafeInteger(request.id) && Number(request.id) > 0
    && Number.isSafeInteger(request.index) && Number(request.index) >= 0
    && Number.isSafeInteger(request.offset) && Number(request.offset) >= 0
    && Number(request.offset) % COMPILE_SOURCE_CHUNK_BYTES === 0;
}

export function sourceChunk(source: string, request: CompileSourceRequest): CompileSourceChunk {
  if (!isCompileSourceRequest(request)) throw new Error("invalid compile source request");
  const bytes = source.length * 2;
  if (bytes > MAX_COMPILE_SOURCE_BYTES || request.offset > bytes
    || (request.offset === bytes && bytes !== 0)) {
    throw new Error("compile source chunk is out of bounds");
  }
  const start = request.offset / 2;
  const end = Math.min(source.length, start + COMPILE_SOURCE_CHUNK_BYTES / 2);
  const data = new ArrayBuffer((end - start) * 2);
  const view = new DataView(data);
  for (let index = start; index < end; index += 1) {
    view.setUint16((index - start) * 2, source.charCodeAt(index), true);
  }
  return { ...request, type: "compileSourceChunk", codeUnits: source.length, data };
}

export function validateSourceChunk(value: unknown, request: CompileSourceRequest): CompileSourceChunk {
  if (!isCompileSourceRequest(request)) throw new Error("invalid compile source request");
  if (!value || typeof value !== "object") throw new Error("invalid compile source chunk");
  const chunk = value as Partial<CompileSourceChunk>;
  if (chunk.type !== "compileSourceChunk" || chunk.id !== request.id
    || chunk.index !== request.index || chunk.offset !== request.offset
    || !Number.isSafeInteger(chunk.codeUnits) || Number(chunk.codeUnits) < 0
    || Number(chunk.codeUnits) * 2 > MAX_COMPILE_SOURCE_BYTES
    || !(chunk.data instanceof ArrayBuffer)) {
    throw new Error("invalid compile source chunk");
  }
  const total = Number(chunk.codeUnits) * 2;
  const expected = Math.min(COMPILE_SOURCE_CHUNK_BYTES, total - request.offset);
  if (expected < 0 || (expected === 0 && total !== 0) || chunk.data.byteLength !== expected) {
    throw new Error("compile source chunk length mismatch");
  }
  return chunk as CompileSourceChunk;
}

export function decodeSourceChunk(value: unknown, request: CompileSourceRequest): {
  text: string;
  codeUnits: number;
  bytes: number;
} {
  const chunk = validateSourceChunk(value, request);
  try {
    const text = sourceDecoder.decode(chunk.data);
    return { text, codeUnits: chunk.codeUnits, bytes: chunk.data.byteLength };
  } catch {
    // Preserve isolated UTF-16 units, including pairs split across chunks.
  }
  const view = new DataView(chunk.data);
  const parts: string[] = [];
  for (let start = 0; start < view.byteLength; start += 8192) {
    const units: number[] = [];
    for (let offset = start; offset < Math.min(view.byteLength, start + 8192); offset += 2) {
      units.push(view.getUint16(offset, true));
    }
    parts.push(String.fromCharCode(...units));
  }
  return { text: parts.join(""), codeUnits: chunk.codeUnits, bytes: chunk.data.byteLength };
}

const sourceDecoder = new TextDecoder("utf-16le", { fatal: true, ignoreBOM: true });
