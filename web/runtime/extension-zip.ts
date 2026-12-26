import { hasOverlayAncestor } from "./provider-paths.js";
import { timeBudget } from "./runtime-helpers.js";

export const MAX_ARCHIVE_BYTES = 128 * 1024 * 1024;
const MAX_EXPANDED_BYTES = 256 * 1024 * 1024;
const MAX_FILE_BYTES = 128 * 1024 * 1024;
const MAX_FILES = 4096;
const decoder = new TextDecoder("utf-8", { fatal: true });
let shiftJis: TextDecoder | undefined;
let eucKr: TextDecoder | undefined;
const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  let crc = value;
  for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  return crc >>> 0;
});

export interface ZipFile {
  readonly path: string;
  readonly data: Blob;
}

const MAX_WINDOW = 128 * 1024;
const EXTRA_BYTES = 64;

function updateCrc(crc: number, data: Uint8Array, start: number, end: number): number {
  for (let i = start; i < end; i++) crc = (crc >>> 8) ^ crcTable[(crc ^ data[i]!) & 0xff]!;
  return crc;
}

async function crc32(data: Uint8Array, checkpoint: ReturnType<typeof timeBudget>, signal?: AbortSignal): Promise<number> {
  let crc = -1;
  for (let i = 0; i < data.length; i += 256 * 1024) {
    const end = Math.min(data.length, i + 256 * 1024);
    crc = updateCrc(crc, data, i, end);
    if (end < data.length) await checkpoint(signal);
  }
  return (crc ^ -1) >>> 0;
}

function zipPath(path: string): string {
  const directory = path.endsWith("/");
  const parts = (directory ? path.slice(0, -1) : path).split("/");
  if (path.includes("\\") || path.includes("\0") || path.startsWith("/") ||
    parts.some((part) => !part || part === "." || part === ".." || /^[a-z]:/i.test(part))) {
    throw new Error(`unsafe ZIP path: ${path}`);
  }
  return path;
}

function unicodePath(name: Uint8Array, view: DataView, start: number, end: number): string | undefined {
  for (let offset = start; offset + 4 <= end;) {
    const tag = view.getUint16(offset, true);
    const length = view.getUint16(offset + 2, true);
    offset += 4;
    if (offset + length > end) break;
    if (tag === 0x7075 && length > 5 && view.getUint8(offset) === 1 &&
        view.getUint32(offset + 1, true) === ((updateCrc(-1, name, 0, name.length) ^ -1) >>> 0)) {
      return decoder.decode(new Uint8Array(view.buffer, view.byteOffset + offset + 5, length - 5));
    }
    offset += length;
  }
}

function tryDecode(name: Uint8Array, encoding: TextDecoder): string | undefined {
  try { return encoding.decode(name); }
  catch { return undefined; }
}

function decodeName(name: Uint8Array, strict: boolean, preferred?: string): { path: string; previousPath?: string } {
  let original = tryDecode(name, decoder);
  if (original === undefined) {
    if (strict) throw new Error("ZIP filenames must be UTF-8");
    const japanese = tryDecode(name, shiftJis ??= new TextDecoder("shift_jis", { fatal: true }));
    const korean = tryDecode(name, eucKr ??= new TextDecoder("euc-kr", { fatal: true }));
    original = japanese ?? korean;
    // CP949 Hangul can also decode as half-width kana or private-use characters.
    if (japanese && korean && /[\uff61-\uff9f\ue000-\uf8ff]/u.test(japanese) && /[가-힣]/u.test(korean)) {
      preferred ??= korean;
    }
  }
  const path = preferred ?? original;
  if (path === undefined) throw new Error("Invalid ZIP filename encoding");
  return { path: zipPath(path), ...(original && path !== original && { previousPath: original }) };
}

async function inflate(input: Blob | Uint8Array, limit: number, signal?: AbortSignal): Promise<Uint8Array> {
  let stream: ReadableStream<Uint8Array>;
  try {
    const source = input instanceof Blob ? input.stream() : new ReadableStream<Uint8Array<ArrayBuffer>>({
      start(controller) {
        controller.enqueue(input as Uint8Array<ArrayBuffer>);
        controller.close();
      },
    });
    stream = source.pipeThrough(new DecompressionStream("deflate-raw"));
  } catch {
    throw new Error("This browser cannot decompress ZIP files");
  }
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      signal?.throwIfAborted();
      const result = await reader.read();
      if (result.done) break;
      size += result.value.byteLength;
      if (size > limit) throw new Error("ZIP expanded size exceeds its declared size");
      chunks.push(result.value);
    }
  } catch (error) {
    await reader.cancel().catch(() => undefined);
    throw error;
  } finally {
    reader.releaseLock();
  }
  const result = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    result.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return result;
}

export async function readExtensionZip(file: Blob): Promise<ZipFile[]> {
  const entries = await openZip(file, {
    maxBytes: MAX_ARCHIVE_BYTES,
    maxExpanded: MAX_EXPANDED_BYTES,
    maxEntries: MAX_FILES,
    maxFileBytes: MAX_FILE_BYTES,
    utf8Only: true,
  });
  const files: ZipFile[] = [];
  const batch = new ZipReadBatch([...entries]);
  for (const entry of entries) {
    files.push({ path: entry.path, data: new Blob([await entry.read(undefined, batch) as Uint8Array<ArrayBuffer>]) });
  }
  return files;
}

export interface ZipEntry {
  readonly path: string;
  readonly previousPath?: string;
  readonly size: number;
  readonly crc: number;
  readonly offset: number;
  readonly end: number;
  read(signal?: AbortSignal, batch?: ZipReadBatch): Promise<Uint8Array>;
}

interface ZipWindow {
  start: number;
  end: number;
  data?: Promise<ArrayBuffer> | null;
}

export class ZipReadBatch {
  readonly #windows = new Map<number, ZipWindow>();
  readonly #active: ZipWindow[] = [];

  constructor(entries: ZipEntry[]) {
    entries.sort((a, b) => a.offset - b.offset);
    for (let first = 0; first < entries.length;) {
      const entry = entries[first]!;
      let end = entry.end;
      let next = first + 1;
      while (next < entries.length) {
        const candidate = entries[next]!;
        if (candidate.offset < end || candidate.offset > end + EXTRA_BYTES || candidate.end - entry.offset > MAX_WINDOW) break;
        end = candidate.end;
        next++;
      }
      if (next > first + 1) {
        const range = { start: entry.offset, end: end + EXTRA_BYTES };
        for (let i = first; i < next; i++) this.#windows.set(entries[i]!.offset, range);
      }
      first = next;
    }
  }

  async read(file: Blob, start: number, end: number): Promise<Uint8Array> {
    const range = this.#windows.get(start);
    if (!range || range.data === null || range.end < end) return readRange(file, start, end);
    if (!range.data) {
      // Once evicted, read individual entries so shuffled archives never refetch a window.
      if (this.#active.length >= 16) this.#active.shift()!.data = null;
      this.#active.push(range);
      range.data = file.slice(range.start, range.end).arrayBuffer();
    }
    const buffer = await range.data;
    return new Uint8Array(buffer, start - range.start, end - start);
  }
}

async function readRange(file: Blob, start: number, end: number): Promise<Uint8Array> {
  const bytes = new Uint8Array(await file.slice(start, end).arrayBuffer());
  if (bytes.length !== end - start) throw new Error("Incomplete ZIP read");
  return bytes;
}

export interface ZipOptions {
  signal?: AbortSignal;
  maxBytes?: number;
  maxExpanded?: number;
  maxEntries?: number;
  maxFileBytes?: number;
  utf8Only?: boolean;
}

export async function openZip(file: Blob, options: ZipOptions = {}): Promise<ZipEntry[]> {
  const { signal } = options;
  const checkpoint = timeBudget();
  signal?.throwIfAborted();
  if (file.size > (options.maxBytes ?? 2 * 1024 * 1024 * 1024)) throw new Error("ZIP archive exceeds the limit");
  const tailStart = Math.max(0, file.size - 65557);
  const tail = await readRange(file, tailStart, file.size);
  signal?.throwIfAborted();
  const tv = new DataView(tail.buffer, tail.byteOffset, tail.byteLength);
  let end = -1;
  for (let n = tail.length - 22; n >= 0; n--) {
    if (tv.getUint32(n, true) === 0x06054b50 && n + 22 + tv.getUint16(n + 20, true) === tail.length) {
      end = n;
      break;
    }
  }
  if (end < 0 || tv.getUint16(end + 4, true) || tv.getUint16(end + 6, true) ||
    tv.getUint16(end + 8, true) !== tv.getUint16(end + 10, true)) throw new Error("Invalid or multi-disk ZIP archive");
  const count = tv.getUint16(end + 10, true);
  const centralSize = tv.getUint32(end + 12, true);
  const centralStart = tv.getUint32(end + 16, true);
  if (count > (options.maxEntries ?? 50000) || centralSize > 64 * 1024 * 1024 ||
    centralStart + centralSize !== tailStart + end) throw new Error("Unsupported ZIP directory");
  const central = await readRange(file, centralStart, centralStart + centralSize);
  const view = new DataView(central.buffer, central.byteOffset, central.byteLength);
  const u16 = (n: number) => view.getUint16(n, true);
  const u32 = (n: number) => view.getUint32(n, true);
  const paths = new Set<string>();
  const directories = new Set<string>();
  const files: ZipEntry[] = [];
  let offset = 0;
  let total = 0;
  for (let i = 0; i < count; i++) {
    if ((i & 255) === 0) await checkpoint(signal);
    if (offset + 46 > central.length || u32(offset) !== 0x02014b50) throw new Error("Invalid ZIP directory entry");
    const flags = u16(offset + 8), method = u16(offset + 10), crc = u32(offset + 16);
    const compressed = u32(offset + 20), size = u32(offset + 24), nameLength = u16(offset + 28);
    const extraStart = offset + 46 + nameLength;
    const extraEnd = extraStart + u16(offset + 30);
    const entryEnd = extraEnd + u16(offset + 32);
    const localOffset = u32(offset + 42);
    if (entryEnd > central.length || u16(offset + 34) !== 0 || (flags & ~0x080e) ||
      (method !== 0 && method !== 8) || (method === 0 && compressed !== size) || localOffset + 30 > centralStart ||
      size > (options.maxFileBytes ?? 256 * 1024 * 1024) ||
      (total += size) > (options.maxExpanded ?? 2 * 1024 * 1024 * 1024)) throw new Error("Unsupported ZIP entry");
    const name = central.slice(offset + 46, extraStart);
    const strict = !!options.utf8Only || !!(flags & 0x800);
    const unicode = strict ? undefined : unicodePath(name, view, extraStart, extraEnd);
    const decoded = decodeName(name, strict, unicode);
    const { path } = decoded;
    const directory = path.endsWith("/");
    const folded = (directory ? path.slice(0, -1) : path).toLowerCase();
    if (paths.has(folded) || directories.has(folded)) throw new Error(`duplicate ZIP path: ${path}`);
    (directory ? directories : paths).add(folded);
    if (directory && size !== 0) throw new Error("Invalid ZIP directory");
    if (!directory) files.push({
      ...decoded, size, crc, offset: localOffset, end: localOffset + 30 + name.length + compressed,
      async read(readSignal?: AbortSignal, batch?: ZipReadBatch) {
        await checkpoint(readSignal);
        const headerEnd = Math.min(centralStart, localOffset + 30 + name.length + (compressed <= MAX_WINDOW ? compressed + EXTRA_BYTES : 0));
        const header = await (batch?.read(file, localOffset, headerEnd) ?? readRange(file, localOffset, headerEnd));
        readSignal?.throwIfAborted();
        const local = new DataView(header.buffer, header.byteOffset, header.byteLength);
        const l16 = (n: number) => local.getUint16(n, true);
        const l32 = (n: number) => local.getUint32(n, true);
        if (l32(0) !== 0x04034b50 || l16(6) !== flags || l16(8) !== method ||
          (!(flags & 8) && (l32(14) !== crc || l32(18) !== compressed || l32(22) !== size))) throw new Error("ZIP headers disagree");
        const localName = l16(26), start = localOffset + 30 + localName + l16(28);
        if (localName !== name.length || start + compressed > centralStart) throw new Error("Invalid ZIP entry bounds");
        const actualName = header.subarray(30, 30 + localName);
        if (!name.every((byte, n) => actualName[n] === byte)) throw new Error("ZIP filenames disagree");
        const packed = start + compressed <= headerEnd ? header.subarray(start - localOffset, start - localOffset + compressed) : undefined;
        const data = method === 0 ? packed ? packed.slice() : await readRange(file, start, start + compressed)
          : await inflate(packed ?? file.slice(start, start + compressed), size, readSignal);
        readSignal?.throwIfAborted();
        if (data.byteLength !== size || await crc32(data, checkpoint, readSignal) !== crc) throw new Error(`Corrupt ZIP entry: ${path}`);
        return data;
      },
    });
    offset = entryEnd;
  }
  if (offset !== central.length) throw new Error("Invalid ZIP directory size");
  for (const path of [...paths, ...directories]) {
    if (hasOverlayAncestor(path, paths)) throw new Error(`ZIP file is also a directory: ${path}`);
  }
  return files;
}

function zipRecords(name: Uint8Array, size: number, crc: number, offset: number) {
  const local = new Uint8Array(30 + name.length), lv = new DataView(local.buffer);
  lv.setUint32(0, 0x04034b50, true); lv.setUint16(4, 20, true); lv.setUint16(6, 0x800, true);
  lv.setUint32(14, crc, true); lv.setUint32(18, size, true); lv.setUint32(22, size, true);
  lv.setUint16(26, name.length, true); local.set(name, 30);
  const record = new Uint8Array(46 + name.length), rv = new DataView(record.buffer);
  rv.setUint32(0, 0x02014b50, true); rv.setUint16(4, 20, true); rv.setUint16(6, 20, true);
  rv.setUint16(8, 0x800, true); rv.setUint32(16, crc, true); rv.setUint32(20, size, true);
  rv.setUint32(24, size, true); rv.setUint16(28, name.length, true); rv.setUint32(42, offset, true);
  record.set(name, 46);
  return { local, record };
}

export async function writeZipStream(
  paths: readonly string[],
  read: (path: string) => Promise<Uint8Array>,
  options: { signal?: AbortSignal; maxBytes?: number } = {},
): Promise<Blob> {
  if (paths.length > 65534) throw new Error("Too many ZIP files");
  if ((options.maxBytes ?? 0xffffffff) < 22) throw new Error("ZIP size exceeds the limit");
  const encoder = new TextEncoder();
  const seen = new Set<string>();
  const checkpoint = timeBudget();
  for (const path of paths) {
    const name = encoder.encode(path);
    if (zipPath(decoder.decode(name)) !== path || path.endsWith("/") || name.length > 65535) throw new Error("Invalid ZIP path");
    const folded = path.toLowerCase();
    if (seen.has(folded)) throw new Error(`duplicate ZIP path: ${path}`);
    seen.add(folded);
  }
  for (const path of seen) {
    if (hasOverlayAncestor(path, seen)) throw new Error(`ZIP file is also a directory: ${path}`);
  }
  const parts: BlobPart[] = [], central: BlobPart[] = [];
  let offset = 0, centralSize = 0;
  for (const path of paths) {
    await checkpoint(options.signal);
    const data = await read(path);
    options.signal?.throwIfAborted();
    const name = encoder.encode(path);
    const next = offset + 30 + name.length + data.length;
    const nextCentral = centralSize + 46 + name.length;
    if (next + nextCentral + 22 > Math.min(options.maxBytes ?? 0xffffffff, 0xffffffff)) throw new Error("ZIP size exceeds the limit");
    const crc = await crc32(data, checkpoint, options.signal);
    const { local, record } = zipRecords(name, data.length, crc, offset);
    parts.push(local, new Blob([data as Uint8Array<ArrayBuffer>])); central.push(record);
    offset = next; centralSize = nextCentral;
  }
  const end = new Uint8Array(22), view = new DataView(end.buffer);
  view.setUint32(0, 0x06054b50, true); view.setUint16(8, paths.length, true); view.setUint16(10, paths.length, true);
  view.setUint32(12, centralSize, true); view.setUint32(16, offset, true);
  return new Blob([...parts, ...central, end], { type: "application/zip" });
}
