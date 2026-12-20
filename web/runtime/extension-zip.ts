export const MAX_ARCHIVE_BYTES = 128 * 1024 * 1024;
const MAX_EXPANDED_BYTES = 256 * 1024 * 1024;
const MAX_FILE_BYTES = 128 * 1024 * 1024;
const MAX_FILES = 4096;
const decoder = new TextDecoder("utf-8", { fatal: true });
const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  let crc = value;
  for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  return crc >>> 0;
});

export interface ZipFile {
  readonly path: string;
  readonly data: Blob;
}

function crc32(data: Uint8Array): number {
  let crc = -1;
  for (const byte of data) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 0xff]!;
  return (crc ^ -1) >>> 0;
}

function zipPath(bytes: Uint8Array): string {
  let path: string;
  try { path = decoder.decode(bytes); } catch { throw new Error("ZIP filenames must be UTF-8"); }
  const directory = path.endsWith("/");
  const parts = (directory ? path.slice(0, -1) : path).split("/");
  if (path.includes("\\") || path.includes("\0") || path.startsWith("/") ||
    parts.some((part) => !part || part === "." || part === ".." || /^[a-z]:/i.test(part))) {
    throw new Error(`unsafe ZIP path: ${path}`);
  }
  return path;
}

async function inflate(input: Blob, limit: number): Promise<Uint8Array> {
  let stream: ReadableStream<Uint8Array>;
  try {
    stream = input.stream().pipeThrough(new DecompressionStream("deflate-raw"));
  } catch {
    throw new Error("This browser cannot decompress ZIP files");
  }
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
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
  for (const entry of entries) {
    files.push({ path: entry.path, data: new Blob([await entry.read() as Uint8Array<ArrayBuffer>]) });
  }
  return files;
}

export interface ZipEntry {
  readonly path: string;
  readonly size: number;
  readonly crc: number;
  read(signal?: AbortSignal): Promise<Uint8Array>;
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
  signal?.throwIfAborted();
  if (file.size > (options.maxBytes ?? 2 * 1024 * 1024 * 1024)) throw new Error("ZIP archive exceeds the limit");
  const read = async (start: number, end: number, requestSignal?: AbortSignal) => {
    requestSignal?.throwIfAborted();
    const bytes = new Uint8Array(await file.slice(start, end).arrayBuffer());
    requestSignal?.throwIfAborted();
    if (bytes.length !== end - start) throw new Error("Incomplete ZIP read");
    return bytes;
  };
  const tailStart = Math.max(0, file.size - 65557);
  const tail = await read(tailStart, file.size, signal);
  const tv = new DataView(tail.buffer);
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
  const central = await read(centralStart, centralStart + centralSize, signal);
  const view = new DataView(central.buffer);
  const u16 = (n: number) => view.getUint16(n, true);
  const u32 = (n: number) => view.getUint32(n, true);
  const paths = new Set<string>();
  const directories = new Set<string>();
  const files: ZipEntry[] = [];
  let offset = 0;
  let total = 0;
  for (let i = 0; i < count; i++) {
    signal?.throwIfAborted();
    if (offset + 46 > central.length || u32(offset) !== 0x02014b50) throw new Error("Invalid ZIP directory entry");
    const flags = u16(offset + 8), method = u16(offset + 10), crc = u32(offset + 16);
    const compressed = u32(offset + 20), size = u32(offset + 24), nameLength = u16(offset + 28);
    const entryEnd = offset + 46 + nameLength + u16(offset + 30) + u16(offset + 32);
    const localOffset = u32(offset + 42);
    if (entryEnd > central.length || u16(offset + 34) !== 0 || (flags & ~0x080e) ||
      (method !== 0 && method !== 8) || (method === 0 && compressed !== size) || localOffset + 30 > centralStart ||
      size > (options.maxFileBytes ?? 256 * 1024 * 1024) ||
      (total += size) > (options.maxExpanded ?? 2 * 1024 * 1024 * 1024)) throw new Error("Unsupported ZIP entry");
    const name = central.slice(offset + 46, offset + 46 + nameLength);
    let path: string;
    try {
      path = zipPath(name);
    } catch (error) {
      if (options.utf8Only || flags & 0x800 || !(error instanceof Error) || error.message !== "ZIP filenames must be UTF-8") throw error;
      let decoded: string;
      try {
        decoded = new TextDecoder("shift_jis", { fatal: true }).decode(name);
      } catch {
        decoded = new TextDecoder("euc-kr", { fatal: true }).decode(name);
      }
      path = zipPath(new TextEncoder().encode(decoded));
    }
    const directory = path.endsWith("/");
    const folded = (directory ? path.slice(0, -1) : path).toLowerCase();
    if (paths.has(folded) || directories.has(folded)) throw new Error(`duplicate ZIP path: ${path}`);
    (directory ? directories : paths).add(folded);
    if (directory && size !== 0) throw new Error("Invalid ZIP directory");
    if (!directory) files.push({
      path, size, crc,
      async read(readSignal?: AbortSignal) {
        const header = await read(localOffset, localOffset + 30, readSignal);
        const local = new DataView(header.buffer);
        const l16 = (n: number) => local.getUint16(n, true);
        const l32 = (n: number) => local.getUint32(n, true);
        if (l32(0) !== 0x04034b50 || l16(6) !== flags || l16(8) !== method ||
          (!(flags & 8) && (l32(14) !== crc || l32(18) !== compressed || l32(22) !== size))) throw new Error("ZIP headers disagree");
        const localName = l16(26), start = localOffset + 30 + localName + l16(28);
        if (localName !== name.length || start + compressed > centralStart) throw new Error("Invalid ZIP entry bounds");
        const actualName = await read(localOffset + 30, localOffset + 30 + localName, readSignal);
        if (!name.every((byte, n) => actualName[n] === byte)) throw new Error("ZIP filenames disagree");
        const data = method === 0 ? await read(start, start + compressed, readSignal)
          : await inflate(file.slice(start, start + compressed), size);
        readSignal?.throwIfAborted();
        if (data.byteLength !== size || crc32(data) !== crc) throw new Error(`Corrupt ZIP entry: ${path}`);
        return data;
      },
    });
    offset = entryEnd;
  }
  if (offset !== central.length) throw new Error("Invalid ZIP directory size");
  for (const path of [...paths, ...directories]) {
    let slash = path.indexOf("/");
    while (slash >= 0) {
      if (paths.has(path.slice(0, slash))) throw new Error(`ZIP file is also a directory: ${path}`);
      slash = path.indexOf("/", slash + 1);
    }
  }
  return files;
}

export function writeZip(files: readonly { path: string; data: Uint8Array }[]): Blob {
  if (files.length > 65534) throw new Error("Too many ZIP files");
  const encoder = new TextEncoder();
  const parts: BlobPart[] = [], central: BlobPart[] = [];
  const paths = new Set<string>();
  let offset = 0, centralSize = 0;
  for (const { path, data } of files) {
    const name = encoder.encode(path);
    if (zipPath(name) !== path || path.endsWith("/") || name.length > 65535) throw new Error("Invalid ZIP path");
    const folded = path.toLowerCase();
    if (paths.has(folded)) throw new Error(`duplicate ZIP path: ${path}`);
    paths.add(folded);
    if (data.length > 0xffffffff || offset + 30 + name.length + data.length > 0xffffffff) throw new Error("ZIP size exceeds the limit");
    const crc = crc32(data);
    const local = new Uint8Array(30 + name.length), lv = new DataView(local.buffer);
    lv.setUint32(0, 0x04034b50, true); lv.setUint16(4, 20, true); lv.setUint16(6, 0x800, true);
    lv.setUint32(14, crc, true); lv.setUint32(18, data.length, true); lv.setUint32(22, data.length, true);
    lv.setUint16(26, name.length, true); local.set(name, 30);
    const record = new Uint8Array(46 + name.length), rv = new DataView(record.buffer);
    rv.setUint32(0, 0x02014b50, true); rv.setUint16(4, 20, true); rv.setUint16(6, 20, true);
    rv.setUint16(8, 0x800, true); rv.setUint32(16, crc, true); rv.setUint32(20, data.length, true);
    rv.setUint32(24, data.length, true); rv.setUint16(28, name.length, true); rv.setUint32(42, offset, true);
    record.set(name, 46);
    parts.push(local, data.slice().buffer); central.push(record);
    offset += local.length + data.length; centralSize += record.length;
  }
  for (const path of paths) {
    let slash = path.indexOf("/");
    while (slash >= 0) {
      if (paths.has(path.slice(0, slash))) throw new Error(`ZIP file is also a directory: ${path}`);
      slash = path.indexOf("/", slash + 1);
    }
  }
  if (offset + centralSize > 0xffffffff) throw new Error("ZIP size exceeds the limit");
  const end = new Uint8Array(22), view = new DataView(end.buffer);
  view.setUint32(0, 0x06054b50, true); view.setUint16(8, files.length, true); view.setUint16(10, files.length, true);
  view.setUint32(12, centralSize, true); view.setUint32(16, offset, true);
  return new Blob([...parts, ...central, end], { type: "application/zip" });
}
