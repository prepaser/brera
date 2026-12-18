import {
  COMPILE_SOURCE_CHUNK_BYTES,
  decodeSourceChunk,
  hashSourceChunk,
  sourceChunk,
  type CompileSourceChunk,
  type CompileSourceRequest,
} from "./compile-source-transfer.js";
import type { CompileSourceSession } from "./compile-source-store.js";
import { schedulerYield } from "./runtime-helpers.js";

const READ_AHEAD_SOURCES = 32;
const READ_AHEAD_BYTES = COMPILE_SOURCE_CHUNK_BYTES;

interface BlobChunk {
  readonly offset: number;
  readonly blob: Blob;
  readonly checksum: string;
}

interface BlobSource {
  readonly codeUnits: number;
  readonly bytes: number;
  readonly chunks: readonly BlobChunk[];
}

export async function createEphemeralCompileSourceSession(
  id: string,
  sources: readonly string[],
  signal?: AbortSignal,
): Promise<CompileSourceSession> {
  const metadata: BlobSource[] = [];
  let deadline = performance.now() + 8;
  for (let index = 0; index < sources.length; index += 1) {
    signal?.throwIfAborted();
    const source = sources[index]!;
    const bytes = source.length * 2;
    const chunks: BlobChunk[] = [];
    const chunkCount = Math.max(1, Math.ceil(bytes / COMPILE_SOURCE_CHUNK_BYTES));
    for (let chunkIndex = 0; chunkIndex < chunkCount; chunkIndex += 1) {
      signal?.throwIfAborted();
      const offset = chunkIndex * COMPILE_SOURCE_CHUNK_BYTES;
      const value = sourceChunk(source, sourceRequest(index, offset));
      const checksum = await hashSourceChunk(value.data);
      signal?.throwIfAborted();
      chunks.push({ offset, blob: new Blob([value.data]), checksum });
      if (performance.now() >= deadline) {
        await schedulerYield();
        signal?.throwIfAborted();
        deadline = performance.now() + 8;
      }
    }
    metadata.push({ codeUnits: source.length, bytes, chunks });
  }
  return new EphemeralCompileSourceSession(id, metadata);
}

class EphemeralCompileSourceSession implements CompileSourceSession {
  readonly persistent = false;
  #sources: readonly BlobSource[] | null;
  readonly #length: number;
  #closed = false;

  constructor(
    readonly id: string,
    sources: readonly BlobSource[],
  ) {
    this.#sources = sources;
    this.#length = sources.length;
  }

  get length(): number {
    return this.#length;
  }

  async read(index: number, signal?: AbortSignal): Promise<string> {
    signal?.throwIfAborted();
    const source = this.source(index);
    const parts: string[] = [];
    for (const chunk of source.chunks) {
      const value = await this.readChunk(index, chunk.offset, signal);
      parts.push(decodeSourceChunk(value, sourceRequest(index, chunk.offset)).text);
    }
    signal?.throwIfAborted();
    return parts.join("");
  }

  async readChunk(index: number, offset: number, signal?: AbortSignal): Promise<CompileSourceChunk & { readonly checksum: string }> {
    this.assertOpen();
    signal?.throwIfAborted();
    if (!Number.isInteger(offset) || offset < 0 || offset % COMPILE_SOURCE_CHUNK_BYTES !== 0) {
      throw new RangeError(`compile source offset ${offset} is invalid`);
    }
    const source = this.source(index);
    if (offset >= source.bytes && source.bytes !== 0) throw new Error(`compile source ${index} is missing`);
    const entry = source.chunks[offset / COMPILE_SOURCE_CHUNK_BYTES];
    if (!entry) throw new Error(`compile source ${index} chunk is missing`);
    const data = await entry.blob.arrayBuffer();
    signal?.throwIfAborted();
    this.assertOpen();
    const expectedBytes = Math.min(COMPILE_SOURCE_CHUNK_BYTES, source.bytes - offset);
    if (data.byteLength !== expectedBytes || data.byteLength % 2 !== 0) {
      throw new Error(`compile source ${index} chunk length mismatch`);
    }
    if (await hashSourceChunk(data) !== entry.checksum) throw new Error(`compile source ${index} chunk is corrupt`);
    signal?.throwIfAborted();
    this.assertOpen();
    const value = {
      ...sourceRequest(index, offset),
      type: "compileSourceChunk" as const,
      codeUnits: source.codeUnits,
      data,
    } satisfies CompileSourceChunk;
    return { ...value, checksum: entry.checksum };
  }

  async readAhead(index: number, signal?: AbortSignal): Promise<readonly (CompileSourceChunk & { readonly checksum: string })[]> {
    this.assertOpen();
    if (!Number.isInteger(index) || index < 0 || index >= this.length) throw new RangeError(`compile source index ${index} is out of range`);
    const selected: number[] = [];
    let bytes = 0;
    for (let sourceIndex = index; sourceIndex < Math.min(this.length, index + READ_AHEAD_SOURCES); sourceIndex += 1) {
      signal?.throwIfAborted();
      const size = Math.min(READ_AHEAD_BYTES, this.source(sourceIndex).bytes);
      if (selected.length && bytes + size > READ_AHEAD_BYTES) break;
      selected.push(sourceIndex);
      bytes += size;
      if (bytes >= READ_AHEAD_BYTES) break;
    }
    const result: (CompileSourceChunk & { readonly checksum: string })[] = [];
    for (const sourceIndex of selected) {
      signal?.throwIfAborted();
      result.push(await this.readChunk(sourceIndex, 0, signal));
    }
    return result;
  }

  async delete(): Promise<void> {
    this.#closed = true;
    this.#sources = null;
  }

  async close(): Promise<void> {
    this.#closed = true;
    this.#sources = null;
  }

  private source(index: number): BlobSource {
    this.assertOpen();
    if (!Number.isInteger(index) || index < 0 || index >= this.#sources!.length) {
      throw new RangeError(`compile source index ${index} is out of range`);
    }
    return this.#sources![index]!;
  }

  private assertOpen(): void {
    if (this.#closed) throw new Error("compile source session is closed");
  }
}

function sourceRequest(index: number, offset: number): CompileSourceRequest {
  return { type: "compileSourceRequest", id: 1, index, offset };
}
