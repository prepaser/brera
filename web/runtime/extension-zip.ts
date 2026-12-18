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
  if (file.size > MAX_ARCHIVE_BYTES) throw new Error("ZIP archive exceeds 128 MiB");
  const bytes = new Uint8Array(await file.arrayBuffer());
  const view = new DataView(bytes.buffer);
  const u16 = (offset: number) => view.getUint16(offset, true);
  const u32 = (offset: number) => view.getUint32(offset, true);
  let end = -1;
  for (let offset = bytes.length - 22; offset >= Math.max(0, bytes.length - 65557); offset--) {
    if (u32(offset) === 0x06054b50 && offset + 22 + u16(offset + 20) === bytes.length) {
      end = offset;
      break;
    }
  }
  if (end < 0 || u16(end + 4) !== 0 || u16(end + 6) !== 0 ||
    u16(end + 8) !== u16(end + 10)) throw new Error("Invalid or multi-disk ZIP archive");
  const count = u16(end + 10);
  const centralSize = u32(end + 12);
  const centralStart = u32(end + 16);
  if (count > MAX_FILES || centralStart + centralSize !== end) throw new Error("Unsupported ZIP directory");
  const files: ZipFile[] = [];
  const paths = new Set<string>();
  const directories = new Set<string>();
  let total = 0;
  let offset = centralStart;
  for (let index = 0; index < count; index++) {
    if (offset + 46 > end || u32(offset) !== 0x02014b50) throw new Error("Invalid ZIP directory entry");
    const flags = u16(offset + 8);
    const method = u16(offset + 10);
    const checksum = u32(offset + 16);
    const compressed = u32(offset + 20);
    const expanded = u32(offset + 24);
    const nameLength = u16(offset + 28);
    const extraLength = u16(offset + 30);
    const commentLength = u16(offset + 32);
    const localOffset = u32(offset + 42);
    const entryEnd = offset + 46 + nameLength + extraLength + commentLength;
    if (entryEnd > end || u16(offset + 34) !== 0 || (flags & ~0x080e) ||
      (method !== 0 && method !== 8)) throw new Error("Unsupported ZIP entry");
    const name = bytes.subarray(offset + 46, offset + 46 + nameLength);
    const path = zipPath(name);
    const isDirectory = path.endsWith("/");
    const folded = (isDirectory ? path.slice(0, -1) : path).toLowerCase();
    if (paths.has(folded) || directories.has(folded)) throw new Error(`duplicate ZIP path: ${path}`);
    (isDirectory ? directories : paths).add(folded);
    if (expanded > MAX_FILE_BYTES || (total += expanded) > MAX_EXPANDED_BYTES) {
      throw new Error("ZIP expanded size exceeds the limit");
    }
    if (localOffset + 30 > centralStart || u32(localOffset) !== 0x04034b50 ||
      u16(localOffset + 6) !== flags || u16(localOffset + 8) !== method) throw new Error("Invalid ZIP local header");
    if (!(flags & 8) && (u32(localOffset + 14) !== checksum || u32(localOffset + 18) !== compressed ||
      u32(localOffset + 22) !== expanded)) throw new Error("ZIP headers disagree");
    const localNameLength = u16(localOffset + 26);
    const localExtraLength = u16(localOffset + 28);
    const start = localOffset + 30 + localNameLength + localExtraLength;
    if (start + compressed > centralStart || localNameLength !== nameLength ||
      !name.every((byte, n) => bytes[localOffset + 30 + n] === byte)) throw new Error("Invalid ZIP entry bounds");
    if (isDirectory) {
      if (expanded !== 0) throw new Error("Invalid ZIP directory");
    } else {
      const data = method === 0 ? bytes.slice(start, start + compressed)
        : await inflate(file.slice(start, start + compressed), expanded);
      if (data.byteLength !== expanded || crc32(data) !== checksum) throw new Error(`Corrupt ZIP entry: ${path}`);
      files.push({ path, data: new Blob([data as Uint8Array<ArrayBuffer>]) });
    }
    offset = entryEnd;
  }
  if (offset !== end) throw new Error("Invalid ZIP directory size");
  for (const path of paths) {
    let slash = path.indexOf("/");
    while (slash >= 0) {
      if (paths.has(path.slice(0, slash))) throw new Error(`ZIP file is also a directory: ${path}`);
      slash = path.indexOf("/", slash + 1);
    }
  }
  return files;
}
