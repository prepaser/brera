import { decode, Encoder, ExtensionCodec } from "@msgpack/msgpack";
import { takePacketBuffer } from "./packet-buffer.js";
import type { CompatibilityProfile } from "./compatibility.generated.js";

import {
  CODEC_FORMAT_VALUES,
  PROTOCOL_VERSION,
  RUNTIME_REQUEST_SCHEMAS,
  RUNTIME_RESPONSE_SCHEMAS,
  type CompileDiagnostic,
  type CompileStats,
  type ConsoleDisplay,
  type CodecDocument,
  type CodecFormat,
  type ProjectDataFile,
  type ReloadIssue,
  type SkippedFunctionDiagnostic,
  type RuntimeRequest,
  type RuntimeResponse,
} from "./protocol-wire.generated.js";
import type {
  AudioCommand,
  GraphicsCommand,
  TextBoxCommand,
  HostRequest,
  HostResponse,
  OutputOp,
  RuntimeFault,
  VmEvent,
  DebugPauseReason,
} from "./protocol-events.generated.js";
export type { CompatibilityProfile };
import {
  AUDIO_COMMAND_VALUES,
  DEBUG_COMMAND_VALUES,
  DEBUG_PAUSE_REASON_VALUES,
  GRAPHICS_COMMAND_VALUES,
  HTML_LAYOUT_OPERATION_VALUES,
  HOST_REQUEST_SCHEMAS,
  HOST_RESPONSE_SCHEMAS,
  INPUT_KIND_VALUES,
  TEXT_BOX_COMMAND_VALUES,
} from "./protocol-events.generated.js";

export {
  PROTOCOL_VERSION,
  type CompileDiagnostic,
  type CompileStats,
  type ConsoleDisplay,
  type CodecDocument,
  type CodecFormat,
  type ProjectDataFile,
  type ReloadIssue,
  type SkippedFunctionDiagnostic,
  type RuntimeRequest,
  type RuntimeResponse,
  type AudioCommand,
  type GraphicsCommand,
  type TextBoxCommand,
  type HostRequest,
  type HostResponse,
  type OutputOp,
  type RuntimeFault,
  type VmEvent,
  type DebugPauseReason,
};

const AUDIO_COMMANDS = new Set<Extract<HostRequest, { kind: "audio" }>["command"]>(
  AUDIO_COMMAND_VALUES,
);
const GRAPHICS_COMMANDS = new Set<
  Extract<HostRequest, { kind: "graphics" }>["command"]
>(GRAPHICS_COMMAND_VALUES);
const TEXT_BOX_COMMANDS = new Set<Extract<HostRequest, { kind: "textBox" }>["command"]>(
  TEXT_BOX_COMMAND_VALUES,
);
const HTML_LAYOUT_OPERATIONS = new Set<
  Extract<HostRequest, { kind: "htmlLayout" }>["operation"]
>(HTML_LAYOUT_OPERATION_VALUES);
const CODEC_FORMATS = new Set(CODEC_FORMAT_VALUES);
const DEBUG_COMMANDS = new Set(DEBUG_COMMAND_VALUES);
const DEBUG_PAUSE_REASONS = new Set(DEBUG_PAUSE_REASON_VALUES);
const INPUT_KINDS = new Set(INPUT_KIND_VALUES);

export interface ProgramSource {
  path: string;
  text: string;
  layer: number;
}

export interface DebugBreakpoint {
  id: number;
  source: number;
  line: number;
  condition: string | null;
  enabled: boolean;
}

export interface DebugBreakpointResolution {
  id: number;
  resolved: boolean;
}

export type DebugCommand = "pause" | "continue" | "stepInto" | "stepOver" | "stepOut";

export interface CompileSourceDescriptor {
  path: string;
  layer: number;
  bytes: bigint | number;
}

export interface ProgramBundle {
  profile: CompatibilityProfile;
  debugMode?: boolean;
  gamebaseVersionDefined?: boolean;
  sources: ProgramSource[];
  hotkeySource?: ProgramSource;
  initialVariables?: BundleVariable[];
  renames?: SourceRename[];
  projectConfig?: ProjectConfig;
  characterTemplates?: CharacterTemplate[];
  indexNames?: IndexName[];
  extendedData?: ExtendedDataConfig;
  dataFiles?: ProjectDataFile[];
}

export function responseSourceOrder(value: unknown, fallbackLength = 0): number[] {
  const candidate = isRecord(value) ? value.sourceOrder : undefined;
  const order = Array.isArray(candidate) ? candidate : [];
  const length = Math.max(fallbackLength, order.length);
  return Array.from({ length }, (_, index) => {
    const source = order[index];
    return typeof source === "number" && Number.isSafeInteger(source) && source >= 0
      ? source
      : index;
  });
}

export interface ExtendedDataConfig {
  saveMaps: string[];
  globalMaps: string[];
  staticMaps: string[];
  saveXmls: string[];
  globalXmls: string[];
  staticXmls: string[];
  saveDataTables: string[];
  globalDataTables: string[];
  staticDataTables: string[];
}

export interface ProjectConfig {
  foregroundColor: number;
  backgroundColor: number;
  focusColor: number;
  fontName: string;
  moneyLabel: string;
  moneyFirst: boolean;
  loadLabel: string;
  drawLineString: string;
  barChar1: string;
  barChar2: string;
  timeupLabel: string;
  maxShopItem: bigint | number;
  titleMenuString0: string;
  titleMenuString1: string;
  comAbleDefault: bigint | number;
  expLevels: (bigint | number)[];
  palamLevels: (bigint | number)[];
  pbandDefault: bigint | number;
  relationDefault: bigint | number;
  stainDefault: (bigint | number)[];
  spCharacters?: boolean;
  varsizeErd?: boolean;
  eastAsianLanguage?: "JAPANESE" | "KOREAN" | "CHINESE_HANS" | "CHINESE_HANT";
  useRename?: boolean;
  useReplace?: boolean;
  useErd?: boolean;
  useSaveFolder?: boolean;
  systemSaveInBinary?: boolean;
  systemSaveInUtf8?: boolean;
  validExtensions?: string[];
  allowLongInputByMouse?: boolean;
}

export interface SourceRename {
  key: string;
  value: string;
}

export interface BundleVariable {
  name: string;
  indices?: (bigint | number)[];
  value?:
    | { type: "int"; value: bigint | number }
    | { type: "string"; value: string };
  dimensions?: number[];
  forbidden?: boolean;
}

export interface CharacterTemplate {
  no: bigint | number;
  csvNo: bigint | number;
  special?: boolean;
  values: BundleVariable[];
}

export interface IndexName {
  variable: string;
  dimension: number;
  name: string;
  index: bigint | number;
  source?: string;
}

export type RuntimeValue =
  | { type: "empty" }
  | { type: "int"; value: bigint | number }
  | { type: "string"; value: string };

export interface SparseArrayDefault<T> {
  dimensions: number[];
  value: T;
}

export type EsavPayload =
  | { type: "int"; value: bigint | number }
  | {
      type: "intArray";
      value: { dimensions: number[]; values: (bigint | number)[] };
    }
  | {
      type: "sparseIntArray" | "sparseIntArrayRange";
      value: {
        dimensions: number[];
        default: bigint | number;
        defaultRanges?: SparseArrayDefault<bigint | number>[] | null;
        values: Array<[bigint | number, bigint | number]>;
      };
    }
  | { type: "string"; value: string }
  | { type: "stringArray"; value: { dimensions: number[]; values: string[] } }
  | {
      type: "sparseStringArray" | "sparseStringArrayRange";
      value: {
        dimensions: number[];
        default: string;
        defaultRanges?: SparseArrayDefault<string>[] | null;
        values: Array<[bigint | number, string]>;
      };
    }
  | { type: "map"; value: [string, string][] }
  | { type: "xml"; value: string }
  | { type: "dataTable"; value: { schema: string; data: string } };

export interface EsavEntry {
  key: string;
  value: EsavPayload;
}

export interface EsavDocument {
  legacyText?: boolean;
  userCharacterVariables?: string[];
  fileType: number;
  code: bigint | number;
  version: bigint | number;
  description: string;
  characters: EsavEntry[][];
  variables: EsavEntry[];
}

export type SavePayload = Exclude<EsavPayload, { type: "sparseIntArray" | "sparseIntArrayRange" | "sparseStringArray" | "sparseStringArrayRange" }>
  | { type: "sparseIntArray"; value: { dimensions: number[]; default: bigint | number; defaultRanges?: SparseArrayDefault<bigint | number>[] | null; values: Array<[bigint | number, bigint | number]> } }
  | { type: "sparseStringArray"; value: { dimensions: number[]; default: string; defaultRanges?: SparseArrayDefault<string>[] | null; values: Array<[bigint | number, string]> } }
  | { type: "legacyIntArray"; value: { dimensions: number[]; rows: Array<Array<{ coordinates: number[]; values: (bigint | number)[][] }>> } };

export interface SaveEntry {
  key: string;
  value: SavePayload;
}

export interface SaveDocument {
  legacyText?: boolean;
  userCharacterVariables?: string[];
  code: bigint | number;
  version: bigint | number;
  description: string;
  characters: SaveEntry[][];
  variables: SaveEntry[];
}

export interface RsavDocument {
  code: number;
  version: number;
  description: string;
  body: unknown;
}

export interface RuntimePacket {
  protocol: typeof PROTOCOL_VERSION;
  request: RuntimeRequest;
}

export interface WorkerMessage {
  id: number;
  packet: ArrayBuffer;
  compileSources?: string[];
  measureArtifact?: boolean;
  compileMemory?: number;
  artifactTiming?: Float64Array;
  cacheGraphics?: boolean;
  saveFiles?: boolean;
  graphicsRead?: GraphicsReadCache;
  graphicsExchanges?: [HostRequest, HostResponse][];
}

export interface GraphicsReadCache {
  id: number;
  x: number;
  y: number;
  width: number;
  height: number;
  data: ArrayBuffer;
}

export interface WorkerReady {
  type: "workerReady";
  protocol: number;
}

export interface WorkerFailure {
  type: "workerFailure";
  message: string;
}

const ERA_UTF16_EXTENSION = 42;

class RawUtf16 {
  public constructor(public readonly value: string) {}
}

const extensionCodec = new ExtensionCodec();
extensionCodec.register({
  type: ERA_UTF16_EXTENSION,
  encode: (value) => {
    if (!(value instanceof RawUtf16)) return null;
    const data = new Uint8Array(value.value.length * 2);
    for (let index = 0; index < value.value.length; index += 1) {
      const unit = value.value.charCodeAt(index);
      data[index * 2] = unit & 0xff;
      data[index * 2 + 1] = unit >>> 8;
    }
    return data;
  },
  decode: (data) => {
    if (data.length % 2 !== 0) throw new Error("Invalid Brera UTF-16 payload");
    const chunks: string[] = [];
    for (let offset = 0; offset < data.length; offset += 8192) {
      const end = Math.min(data.length, offset + 8192);
      const units = new Array<number>((end - offset) / 2);
      for (let index = offset; index < end; index += 2) {
        units[(index - offset) / 2] = data[index]! | (data[index + 1]! << 8);
      }
      chunks.push(String.fromCharCode(...units));
    }
    return chunks.join("");
  },
});

export function hasIsolatedSurrogate(value: string): boolean {
  // Scan code units cheaply first. In Unicode mode only unpaired surrogates match.
  return /[\uD800-\uDFFF]/.test(value) && /[\uD800-\uDFFF]/u.test(value);
}

function preparePacket(value: unknown, depth = 1): unknown {
  if (depth > 100) throw new Error(`Too deep objects in depth ${depth}`);
  if (typeof value === "string") {
    return hasIsolatedSurrogate(value) ? new RawUtf16(value) : value;
  }
  if (Array.isArray(value)) return value.map((entry) => preparePacket(entry, depth + 1));
  if (value instanceof Map) {
    throw new TypeError("Map values are not supported in MessagePack packets");
  }
  if (
    value === null ||
    typeof value !== "object" ||
    ArrayBuffer.isView(value) ||
    value instanceof Date ||
    value instanceof RawUtf16
  ) {
    return value;
  }
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  return Object.fromEntries(
    Object.entries(value).map(([key, entry]) => [key, preparePacket(entry, depth + 1)]),
  );
}

export function encodePacket(value: unknown, options: { initialBufferSize?: number } = {}): Uint8Array {
  const encoder = new Encoder({ extensionCodec, useBigInt64: true, ...options });
  return new Uint8Array(takePacketBuffer(encoder.encodeSharedRef(preparePacket(value))));
}

export function encodeRuntimePacket(request: RuntimeRequest): Uint8Array {
  const packet: RuntimePacket = { protocol: PROTOCOL_VERSION, request };
  if ((request.type === "loadArtifact" || request.type === "reloadArtifact") && request.artifact.byteLength >= 0x1_0000) {
    // Measure the envelope alone so the encoder never doubles a full-sized cached program.
    const empty = encodePacket({ ...packet, request: { ...request, artifact: new Uint8Array() } });
    const bytes = request.artifact.byteLength;
    const initialBufferSize = empty.byteLength - encodeBinaryHeader(0).length + encodeBinaryHeader(bytes).length + bytes;
    return encodePacket(packet, { initialBufferSize });
  }
  return encodePacket(packet);
}

export const PACKET_CHUNK_BYTES = 1 << 20;

interface PacketChunkState {
  readonly encoder: Encoder;
  readonly textEncoder: TextEncoder;
  readonly signal: AbortSignal | undefined;
  deadline: number;
  scratch: Uint8Array | null;
}

/** Consume each chunk before advancing; never transfer its buffer. With snapshot disabled, keep the input stable. */
export function encodePacketChunks(
  value: unknown,
  signal?: AbortSignal,
  options: { readonly snapshot?: boolean } = {},
): AsyncGenerator<Uint8Array> {
  signal?.throwIfAborted();
  const snapshot = options.snapshot === false ? value : snapshotPacketValue(value);
  return coalescePacketChunks(encodePreparedPacketChunks(snapshot, 1, {
    encoder: new Encoder({ extensionCodec, useBigInt64: true }),
    textEncoder: new TextEncoder(),
    signal,
    deadline: performance.now() + 8,
    scratch: null,
  }), signal);
}

async function* coalescePacketChunks(
  chunks: Generator<Uint8Array | null>,
  signal?: AbortSignal,
): AsyncGenerator<Uint8Array> {
  let buffer: Uint8Array = new Uint8Array(8192);
  let size = 0;
  for (const chunk of chunks) {
    signal?.throwIfAborted();
    if (chunk === null) {
      await new Promise<void>(resolve => globalThis.setTimeout(resolve, 0));
      signal?.throwIfAborted();
      continue;
    }
    if (chunk.byteLength >= 65_536) {
      if (size > 0) {
        yield buffer.subarray(0, size);
        size = 0;
      }
      yield chunk;
      continue;
    }
    let offset = 0;
    while (offset < chunk.byteLength) {
      if (size === buffer.byteLength) {
        if (buffer.byteLength < PACKET_CHUNK_BYTES) {
          const grown = new Uint8Array(Math.min(PACKET_CHUNK_BYTES, buffer.byteLength * 2));
          grown.set(buffer);
          buffer = grown;
        } else {
          yield buffer;
          size = 0;
        }
      }
      const length = Math.min(chunk.byteLength - offset, buffer.byteLength - size);
      buffer.set(chunk.subarray(offset, offset + length), size);
      offset += length;
      size += length;
    }
  }
  if (size > 0) yield buffer.subarray(0, size);
}

function snapshotPacketValue(value: unknown, depth = 1): unknown {
  if (depth > 100) throw new Error(`Too deep objects in depth ${depth}`);
  if (value instanceof Map) throw new TypeError("Map values are not supported in MessagePack packets");
  if (value instanceof RawUtf16) return value;
  if (value instanceof Date) return new Date(value.getTime());
  if (value instanceof ArrayBuffer) return new Uint8Array(value.slice(0));
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
  }
  if (Array.isArray(value)) return value.map(entry => snapshotPacketValue(entry, depth + 1));
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, snapshotPacketValue(entry, depth + 1)]));
  }
  return value;
}

function* encodePreparedPacketChunks(
  value: unknown,
  depth: number,
  state: PacketChunkState,
): Generator<Uint8Array | null> {
  state.signal?.throwIfAborted();
  if (performance.now() >= state.deadline) {
    yield null;
    state.deadline = performance.now() + 8;
  }
  if (depth > 100) throw new Error(`Too deep objects in depth ${depth}`);
  if (value instanceof RawUtf16) {
    yield* encodeRawUtf16Chunks(value.value, state);
    return;
  }
  if (value instanceof Date) {
    yield state.encoder.encodeSharedRef(value);
    return;
  }
  if (typeof value === "string") {
    yield* encodeStringChunks(value, state, true);
    return;
  }
  if (value instanceof ArrayBuffer) {
    yield* encodeBinaryChunks(new Uint8Array(value), state);
    return;
  }
  if (ArrayBuffer.isView(value)) {
    yield* encodeBinaryChunks(new Uint8Array(value.buffer, value.byteOffset, value.byteLength), state);
    return;
  }
  if (Array.isArray(value)) {
    yield encodeArrayHeader(value.length);
    for (const entry of value) yield* encodePreparedPacketChunks(entry, depth + 1, state);
    return;
  }
  if (value instanceof Map) throw new TypeError("Map values are not supported in MessagePack packets");
  if (value !== null && typeof value === "object") {
    const keys = Object.keys(value);
    yield encodeMapHeader(keys.length);
    for (const key of keys) {
      yield* encodeStringChunks(key, state, false);
      yield* encodePreparedPacketChunks((value as Record<string, unknown>)[key], depth + 1, state);
    }
    return;
  }
  yield state.encoder.encodeSharedRef(value);
}

function* encodeStringChunks(
  value: string,
  state: PacketChunkState,
  preserveUtf16: boolean,
): Generator<Uint8Array | null> {
  if (value.length <= 65_536) {
    yield state.encoder.encodeSharedRef(preserveUtf16 && hasIsolatedSurrogate(value) ? new RawUtf16(value) : value);
    return;
  }
  if (value.length * 3 <= PACKET_CHUNK_BYTES) {
    if (preserveUtf16 && hasIsolatedSurrogate(value)) {
      yield* encodeRawUtf16Chunks(value, state);
      return;
    }
    const buffer = scratch(state);
    const { written } = state.textEncoder.encodeInto(value, buffer);
    yield encodeStringHeader(written);
    yield buffer.subarray(0, written);
    return;
  }
  let bytes = 0;
  let checkpoint = 65_536;
  for (let index = 0; index < value.length; index += 1) {
    const unit = value.charCodeAt(index);
    const next = index + 1 < value.length ? value.charCodeAt(index + 1) : 0;
    const pair = unit >= 0xd800 && unit <= 0xdbff && next >= 0xdc00 && next <= 0xdfff;
    if (preserveUtf16 && unit >= 0xd800 && unit <= 0xdfff && !pair) {
      yield* encodeRawUtf16Chunks(value, state);
      return;
    }
    bytes += utf8UnitWidth(unit, next);
    if (pair) index += 1;
    if (index >= checkpoint) {
      checkpoint = index + 65_536;
      state.signal?.throwIfAborted();
      if (performance.now() >= state.deadline) {
        yield null;
        state.deadline = performance.now() + 8;
      }
    }
  }
  yield encodeStringHeader(bytes);
  let offset = 0;
  while (offset < value.length) {
    state.signal?.throwIfAborted();
    if (performance.now() >= state.deadline) {
      yield null;
      state.deadline = performance.now() + 8;
    }
    const buffer = scratch(state);
    const { read, written } = state.textEncoder.encodeInto(value.slice(offset), buffer);
    yield buffer.subarray(0, written);
    offset += read;
  }
}

function scratch(state: PacketChunkState): Uint8Array {
  return state.scratch ??= new Uint8Array(PACKET_CHUNK_BYTES);
}

function* encodeRawUtf16Chunks(value: string, state: PacketChunkState): Generator<Uint8Array | null> {
  const bytes = value.length * 2;
  yield encodeExtensionHeader(bytes, ERA_UTF16_EXTENSION);
  for (let offset = 0; offset < value.length; offset += PACKET_CHUNK_BYTES / 2) {
    state.signal?.throwIfAborted();
    if (performance.now() >= state.deadline) {
      yield null;
      state.deadline = performance.now() + 8;
    }
    const end = Math.min(value.length, offset + PACKET_CHUNK_BYTES / 2);
    const chunk = scratch(state).subarray(0, (end - offset) * 2);
    for (let index = offset; index < end; index += 1) {
      const unit = value.charCodeAt(index);
      chunk[(index - offset) * 2] = unit & 0xff;
      chunk[(index - offset) * 2 + 1] = unit >>> 8;
    }
    yield chunk;
  }
}

function* encodeBinaryChunks(value: Uint8Array, state: PacketChunkState): Generator<Uint8Array | null> {
  yield encodeBinaryHeader(value.byteLength);
  for (let offset = 0; offset < value.byteLength; offset += PACKET_CHUNK_BYTES) {
    state.signal?.throwIfAborted();
    if (performance.now() >= state.deadline) {
      yield null;
      state.deadline = performance.now() + 8;
    }
    yield value.subarray(offset, Math.min(value.byteLength, offset + PACKET_CHUNK_BYTES));
  }
}

function encodeStringHeader(bytes: number): Uint8Array {
  if (bytes >= 0x1_0000_0000) throw new Error(`Too long string: ${bytes} bytes in UTF-8`);
  if (bytes < 32) return Uint8Array.of(0xa0 | bytes);
  if (bytes < 0x100) return Uint8Array.of(0xd9, bytes);
  if (bytes < 0x1_0000) return Uint8Array.of(0xda, bytes >>> 8, bytes & 0xff);
  return Uint8Array.of(0xdb, bytes >>> 24, bytes >>> 16 & 0xff, bytes >>> 8 & 0xff, bytes & 0xff);
}

function encodeBinaryHeader(bytes: number): Uint8Array {
  if (bytes >= 0x1_0000_0000) throw new Error(`Too large binary: ${bytes}`);
  if (bytes < 0x100) return Uint8Array.of(0xc4, bytes);
  if (bytes < 0x1_0000) return Uint8Array.of(0xc5, bytes >>> 8, bytes & 0xff);
  return Uint8Array.of(0xc6, bytes >>> 24, bytes >>> 16 & 0xff, bytes >>> 8 & 0xff, bytes & 0xff);
}

function encodeExtensionHeader(bytes: number, type: number): Uint8Array {
  if (bytes >= 0x1_0000_0000) throw new Error(`Too large extension object: ${bytes}`);
  if (bytes === 1) return Uint8Array.of(0xd4, type);
  if (bytes === 2) return Uint8Array.of(0xd5, type);
  if (bytes === 4) return Uint8Array.of(0xd6, type);
  if (bytes === 8) return Uint8Array.of(0xd7, type);
  if (bytes === 16) return Uint8Array.of(0xd8, type);
  if (bytes < 0x100) return Uint8Array.of(0xc7, bytes, type);
  if (bytes < 0x1_0000) return Uint8Array.of(0xc8, bytes >>> 8, bytes & 0xff, type);
  return Uint8Array.of(0xc9, bytes >>> 24, bytes >>> 16 & 0xff, bytes >>> 8 & 0xff, bytes & 0xff, type);
}

function encodeArrayHeader(length: number): Uint8Array {
  if (length >= 0x1_0000_0000) throw new Error(`Too large array: ${length}`);
  if (length < 16) return Uint8Array.of(0x90 | length);
  if (length < 0x1_0000) return Uint8Array.of(0xdc, length >>> 8, length & 0xff);
  return Uint8Array.of(0xdd, length >>> 24, length >>> 16 & 0xff, length >>> 8 & 0xff, length & 0xff);
}

function encodeMapHeader(length: number): Uint8Array {
  if (length >= 0x1_0000_0000) throw new Error(`Too large map: ${length}`);
  if (length < 16) return Uint8Array.of(0x80 | length);
  if (length < 0x1_0000) return Uint8Array.of(0xde, length >>> 8, length & 0xff);
  return Uint8Array.of(0xdf, length >>> 24, length >>> 16 & 0xff, length >>> 8 & 0xff, length & 0xff);
}

function utf8UnitWidth(unit: number, next: number): number {
  if (unit <= 0x7f) return 1;
  if (unit <= 0x7ff) return 2;
  if (unit >= 0xd800 && unit <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) return 4;
  return 3;
}

export function decodePacket<T>(value: ArrayBuffer | Uint8Array): T {
  return decode(value, { extensionCodec, useBigInt64: true }) as T;
}

function matchesProtocolSchema(
  value: Record<string, unknown>,
  schema: Record<string, string>,
): boolean {
  return Object.entries(schema).every(([field, type]) =>
    isProtocolField(value[field], type),
  );
}

export function assertRequest(value: unknown): RuntimeRequest {
  if (!isRecord(value) || typeof value.type !== "string") {
    throw new Error("invalid Brera request");
  }
  const schemas = RUNTIME_REQUEST_SCHEMAS as Record<string, Record<string, string>>;
  const schema = schemas[value.type];
  if (!schema || !matchesProtocolSchema(value, schema)) {
    throw new Error(`invalid Brera ${value.type} request`);
  }
  return value as unknown as RuntimeRequest;
}

export function assertResponse(value: unknown): RuntimeResponse {
  if (!isRecord(value) || typeof value.type !== "string") {
    throw new Error("invalid Brera response");
  }
  const schemas = RUNTIME_RESPONSE_SCHEMAS as Record<string, Record<string, string>>;
  const schema = schemas[value.type];
  if (!schema || !matchesProtocolSchema(value, schema)) {
    throw new Error(`invalid Brera ${value.type} response`);
  }
  switch (value.type) {
    case "ready":
      if (value.protocol !== PROTOCOL_VERSION) {
        throw new Error(`invalid Brera ${value.type} response`);
      }
      break;
    case "compileFailed":
      if (!Array.isArray(value.diagnostics) || value.diagnostics.length === 0) {
        throw new Error(`invalid Brera ${value.type} response`);
      }
      break;
  }
  return value as unknown as RuntimeResponse;
}

function isCompileDiagnostic(value: unknown): boolean {
  return (
    isRecord(value) &&
    (value.severity === "error" || value.severity === "warning") &&
    typeof value.code === "string" &&
    typeof value.message === "string" &&
    isSpan(value.span)
  );
}

function isCompileStats(value: unknown): boolean {
  return (
    isRecord(value) &&
    isProtocolField(value.sourceCount, "u32") &&
    isProtocolField(value.sourceBytes, "u64") &&
    isProtocolField(value.functionCount, "u32") &&
    isProtocolField(value.callableFunctions, "u32") &&
    isProtocolField(value.skippedFunctions, "u32") &&
    isProtocolField(value.instructionCount, "u32")
  );
}

function isConsoleDisplay(value: unknown): boolean {
  return (
    isRecord(value) &&
    isProtocolField(value.windowX, "i32") &&
    isProtocolField(value.windowY, "i32") &&
    isProtocolField(value.fontSize, "i32") &&
    isProtocolField(value.lineHeight, "i32") &&
    typeof value.sizableWindow === "boolean" &&
    typeof value.buttonWrap === "boolean" &&
    typeof value.legacyLinefeed === "boolean" &&
    isProtocolField(value.maxLog, "i32") &&
    typeof value.useMouse === "boolean" &&
    typeof value.useKeyMacro === "boolean" &&
    typeof value.fontName === "string" &&
    typeof value.drawLineString === "string" &&
    isProtocolField(value.foregroundColor, "u32") &&
    isProtocolField(value.backgroundColor, "u32")
  );
}

function isSkippedFunctionDiagnostic(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.name === "string" &&
    isSpan(value.span) &&
    Array.isArray(value.diagnostics) &&
    value.diagnostics.every(isCompileDiagnostic)
  );
}

const SPECIAL_CAPABILITIES = new Set(["map", "gfx", "html", "font", "sprite", "audio"]);

function isExecutionSummary(value: unknown): boolean {
  return (
    isRecord(value) &&
    Array.isArray(value.functions) &&
    value.functions.every((entry) => typeof entry === "string") &&
    Array.isArray(value.builtins) &&
    value.builtins.every((entry) => typeof entry === "string") &&
    Array.isArray(value.specialCapabilities) &&
    value.specialCapabilities.every(
      (entry) => typeof entry === "string" && SPECIAL_CAPABILITIES.has(entry),
    )
  );
}

function isReloadIssue(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.kind === "string" &&
    isProtocolField(value.index, "nullable:u32") &&
    (value.current === null || typeof value.current === "string") &&
    (value.candidate === null || typeof value.candidate === "string")
  );
}

function isApproximationEvent(value: unknown): boolean {
  return (
    isRecord(value) &&
    typeof value.builtin === "string" &&
    typeof value.reason === "string" &&
    isSpan(value.span) &&
    isProtocolField(value.count, "u64")
  );
}

function isDebugBreakpoint(value: unknown): boolean {
  return (
    isRecord(value) &&
    isProtocolField(value.id, "u32") &&
    isProtocolField(value.source, "u32") &&
    isProtocolField(value.line, "u32") &&
    (value.condition === null || typeof value.condition === "string") &&
    typeof value.enabled === "boolean"
  );
}

function isDebugBreakpointResolution(value: unknown): boolean {
  return isRecord(value) && isProtocolField(value.id, "u32") && typeof value.resolved === "boolean";
}

export function assertWorkerMessage(value: unknown): WorkerMessage {
  if (
    !isRecord(value) ||
    !Number.isSafeInteger(value.id) ||
    Number(value.id) < 1 ||
    !(value.packet instanceof ArrayBuffer) ||
    (value.measureArtifact !== undefined && typeof value.measureArtifact !== "boolean") ||
    (value.compileMemory !== undefined && (!Number.isSafeInteger(value.compileMemory) || Number(value.compileMemory) <= 0)) ||
    (value.artifactTiming !== undefined && (!(value.artifactTiming instanceof Float64Array) || value.artifactTiming.length !== 4)) ||
    (value.saveFiles !== undefined && typeof value.saveFiles !== "boolean") ||
    (value.cacheGraphics !== undefined && typeof value.cacheGraphics !== "boolean") ||
    (value.graphicsRead !== undefined && !isGraphicsReadCache(value.graphicsRead)) ||
    (value.graphicsExchanges !== undefined &&
      (!Array.isArray(value.graphicsExchanges) || value.graphicsExchanges.length > 256 ||
        !value.graphicsExchanges.every((exchange) => Array.isArray(exchange) && exchange.length === 2 &&
          isHostRequest(exchange[0]) && isHostResponse(exchange[1])))) ||
    (value.compileSources !== undefined &&
      (!Array.isArray(value.compileSources) ||
        !value.compileSources.every((source) => typeof source === "string")))
  ) {
    throw new Error("invalid Brera worker message");
  }
  return value as unknown as WorkerMessage;
}

function isGraphicsReadCache(value: unknown): value is GraphicsReadCache {
  return isRecord(value) && Number.isSafeInteger(value.id) && Number.isSafeInteger(value.x) &&
    Number.isSafeInteger(value.y) && Number.isSafeInteger(value.width) && Number.isSafeInteger(value.height) &&
    Number(value.x) >= 0 && Number(value.y) >= 0 && Number(value.width) > 0 && Number(value.width) <= 256 &&
    Number(value.height) > 0 && Number(value.height) <= 256 && value.data instanceof ArrayBuffer &&
    value.data.byteLength === Number(value.width) * Number(value.height) * 4;
}

export function assertWorkerReady(value: unknown): WorkerReady {
  if (
    !isRecord(value) ||
    value.type !== "workerReady" ||
    value.protocol !== PROTOCOL_VERSION
  ) {
    throw new Error("invalid Brera worker ready message");
  }
  return value as unknown as WorkerReady;
}

export function isWorkerFailure(value: unknown): value is WorkerFailure {
  return isRecord(value) && value.type === "workerFailure" && typeof value.message === "string";
}

function isVmEvent(value: unknown): value is VmEvent {
  if (!isRecord(value) || typeof value.type !== "string") return false;
  switch (value.type) {
    case "outputBatch":
      return Array.isArray(value.ops) && value.ops.every(isOutputOp);
    case "needInput":
      return (
        isSetMember(INPUT_KINDS, value.kind) &&
        typeof value.one === "boolean" &&
        isProtocolField(value.generation, "u64") &&
        isProtocolField(value.inputSite, "optional:string") &&
        isProtocolField(value.timeoutMs, "nullable:u32") &&
        typeof value.displayTimeRemain === "boolean" &&
        isProtocolField(value.timeoutMessage, "nullable:string") &&
        isProtocolField(value.animationIntervalMs, "nullable:u32") &&
        typeof value.canClick === "boolean" &&
        typeof value.acceptButtons === "boolean" &&
        typeof value.acceptInput === "boolean" &&
        isProtocolField(value.stopMesskip, "optional:bool")
      );
    case "hostRequest":
      return isProtocolField(value.id, "u64") && isHostRequest(value.request);
    case "debugPause":
      return (
        isSetMember(DEBUG_PAUSE_REASONS, value.reason) &&
        isProtocolField(value.breakpointId, "nullable:u32") &&
        typeof value.function === "string" &&
        isSpan(value.span) &&
        isProtocolField(value.depth, "u32") &&
        isProtocolField(value.fault, "nullable:RuntimeFault")
      );
    case "yield":
      return true;
    case "halt":
      return isProtocolField(value.result, "i64");
    case "quit":
      return typeof value.restart === "boolean" && typeof value.confirm === "boolean";
    case "fault":
      return isRuntimeFault(value.fault);
    default:
      return false;
  }
}

function isOutputOp(value: unknown): value is OutputOp {
  if (!isRecord(value) || typeof value.op !== "string") return false;
  switch (value.op) {
    case "column":
      return isProtocolField(value.cells, "u32") && isProtocolField(value.length, "u32") &&
        isProtocolField(value.padding, "u32") && typeof value.right === "boolean";
    case "text":
    case "plainText":
    case "singleLine":
    case "reuse":
    case "debugText":
      return typeof value.text === "string";
    case "newline":
    case "debugNewline":
    case "debugClear":
    case "breakButton":
      return true;
    case "clear":
      return isProtocolField(value.lines, "u32");
    case "redraw":
      return isProtocolField(value.mode, "i32");
    case "color":
    case "background":
      return isProtocolField(value.rgb, "nullable:u32");
    case "buttonColor":
      return isProtocolField(value.rgb, "nullable:u32");
    case "surfaceBackground":
      return isProtocolField(value.rgb, "u32");
    case "rule":
      return isProtocolField(value.pattern, "nullable:string");
    case "button":
      return typeof value.label === "string" && isRuntimeValue(value.value);
    case "buttonGroup":
      return value.value === null || isRuntimeValue(value.value);
    case "font":
      return isProtocolField(value.name, "nullable:string");
    case "style":
      return isProtocolField(value.bits, "i32");
    case "alignment":
      return value.value === "LEFT" || value.value === "CENTER" || value.value === "RIGHT";
    case "noBreak":
      return typeof value.enabled === "boolean";
    case "position":
      return isProtocolField(value.x, "nullable:i32");
    case "image":
      return (
        typeof value.source === "string" &&
        isProtocolField(value.buttonSource, "nullable:string") &&
        isProtocolField(value.mappingSource, "nullable:string") &&
        isProtocolField(value.height, "i32") &&
        typeof value.heightPx === "boolean" &&
        isProtocolField(value.width, "i32") &&
        typeof value.widthPx === "boolean" &&
        isProtocolField(value.y, "i32") &&
        typeof value.yPx === "boolean" &&
        typeof value.alt === "string" &&
        isProtocolField(value.value, "nullable:RuntimeValue")
      );
    case "space":
      return isProtocolField(value.width, "i32") && typeof value.widthPx === "boolean";
    case "rectangle":
      return (
        isProtocolField(value.x, "i32") &&
        typeof value.xPx === "boolean" &&
        isProtocolField(value.y, "i32") &&
        typeof value.yPx === "boolean" &&
        isProtocolField(value.width, "i32") &&
        typeof value.widthPx === "boolean" &&
        isProtocolField(value.height, "i32") &&
        typeof value.heightPx === "boolean" &&
        isProtocolField(value.color, "u32") &&
        isProtocolField(value.buttonColor, "u32") &&
        typeof value.alt === "string" &&
        isProtocolField(value.value, "nullable:RuntimeValue")
      );
    case "division":
      return (
        isProtocolField(value.x, "i32") &&
        typeof value.xPx === "boolean" &&
        isProtocolField(value.y, "i32") &&
        typeof value.yPx === "boolean" &&
        isProtocolField(value.width, "i32") &&
        typeof value.widthPx === "boolean" &&
        isProtocolField(value.height, "i32") &&
        typeof value.heightPx === "boolean" &&
        isProtocolField(value.depth, "i32") &&
        isProtocolField(value.color, "nullable:u32") &&
        typeof value.relative === "boolean" &&
        isQuad(value.margin, (item) => isProtocolField(item, "i32")) &&
        isQuad(value.marginPx, (item) => typeof item === "boolean") &&
        isQuad(value.padding, (item) => isProtocolField(item, "i32")) &&
        isQuad(value.paddingPx, (item) => typeof item === "boolean") &&
        isQuad(value.border, (item) => isProtocolField(item, "i32")) &&
        isQuad(value.borderPx, (item) => typeof item === "boolean") &&
        isQuad(value.radius, (item) => isProtocolField(item, "i32")) &&
        isQuad(value.radiusPx, (item) => typeof item === "boolean") &&
        isQuad(value.borderColors, (item) => isProtocolField(item, "nullable:u32")) &&
        typeof value.head === "string" &&
        Array.isArray(value.ops) &&
        value.ops.every(isOutputOp)
      );
    case "htmlIsland":
      return Array.isArray(value.ops) && value.ops.every(isOutputOp);
    case "htmlIslandClear":
      return true;
    case "tooltip":
      return (
        isProtocolField(value.content, "nullable:string") &&
        typeof value.image === "boolean" &&
        typeof value.custom === "boolean" &&
        isProtocolField(value.foreground, "u32") &&
        isProtocolField(value.background, "u32") &&
        isProtocolField(value.delay, "u32") &&
        isProtocolField(value.duration, "u32") &&
        typeof value.font === "string" &&
        isProtocolField(value.fontSize, "i64") &&
        isProtocolField(value.format, "i32")
      );
    default:
      return false;
  }
}

function isQuad(value: unknown, item: (value: unknown) => boolean): boolean {
  return Array.isArray(value) && (value.length === 0 || value.length === 4) && value.every(item);
}

function isRuntimeValue(value: unknown): value is RuntimeValue {
  if (!isRecord(value)) return false;
  if (value.type === "empty") return true;
  if (value.type === "int") return isProtocolField(value.value, "i64");
  return value.type === "string" && typeof value.value === "string";
}

function isHostRequest(value: unknown): value is HostRequest {
  if (!isRecord(value) || typeof value.kind !== "string") return false;
  const schemas = HOST_REQUEST_SCHEMAS as Record<string, Record<string, string>>;
  const schema = schemas[value.kind];
  if (!schema) return false;
  if (!matchesProtocolSchema(value, schema)) {
    return false;
  }
  switch (value.kind) {
    case "clientSize":
      return value.dimension === "width" || value.dimension === "height";
    case "keyState":
      return (
        typeof value.keyCode === "number" &&
        value.keyCode >= 0 &&
        value.keyCode <= 0xff
      );
    case "mousePosition":
      return value.dimension === "x" || value.dimension === "y";
    case "htmlLayout":
      return (
        value.operation === "length" ||
        value.operation === "lines" ||
        value.operation === "substring"
      );
    case "textBoxPosition": {
      const fields = [value.x, value.y, value.width];
      return fields.every((field) => field === null) || fields.every((field) => field !== null);
    }
    case "spriteState":
      return (
        (value.property === "width" ||
          value.property === "height" ||
          value.property === "x" ||
          value.property === "y")
      );
    default:
      return true;
  }
}

export function isHostResponse(value: unknown): value is HostResponse {
  if (!isRecord(value) || typeof value.type !== "string") return false;
  const schemas = HOST_RESPONSE_SCHEMAS as Record<string, Record<string, string>>;
  const schema = schemas[value.type];
  return schema !== undefined && matchesProtocolSchema(value, schema);
}

function isProtocolField(value: unknown, type: string): boolean {
  if (type.startsWith("optional:")) {
    return value === undefined || isProtocolField(value, type.slice(9));
  }
  if (type.startsWith("nullable:")) {
    return value === null || isProtocolField(value, type.slice(9));
  }
  if (type.startsWith("array:")) {
    return Array.isArray(value) && value.every((item) => isProtocolField(item, type.slice(6)));
  }
  if (type.startsWith("box:") || type.startsWith("arc:")) return isProtocolField(value, type.slice(4));
  if (type.startsWith("tuple:")) {
    const members = type.slice(6).split(",");
    return (
      Array.isArray(value) &&
      value.length === members.length &&
      members.every((member, index) => isProtocolField(value[index], member))
    );
  }
  switch (type) {
    case "string":
      return typeof value === "string";
    case "bool":
      return typeof value === "boolean";
    case "i32":
      return isI32(value);
    case "i64":
      return isIntegerRange(value, -(1n << 63n), (1n << 63n) - 1n);
    case "u32":
      return (
        typeof value === "number" &&
        Number.isInteger(value) &&
        value >= 0 &&
        value <= 0xffff_ffff
      );
    case "u64":
      return isIntegerRange(value, 0n, (1n << 64n) - 1n);
    case "bytes":
    case "byteVec":
      return value instanceof Uint8Array;
    case "RuntimeValue":
      return isRuntimeValue(value);
    case "RuntimeFault":
      return isRuntimeFault(value);
    case "Span":
      return isSpan(value);
    case "CompileDiagnostic":
      return isCompileDiagnostic(value);
    case "CompileStats":
      return isCompileStats(value);
    case "ConsoleDisplay":
      return isConsoleDisplay(value);
    case "SkippedFunctionDiagnostic":
      return isSkippedFunctionDiagnostic(value);
    case "ReloadIssue":
      return isReloadIssue(value);
    case "ApproximationEvent":
      return isApproximationEvent(value);
    case "DebugBreakpoint":
      return isDebugBreakpoint(value);
    case "DebugBreakpointResolution":
      return isDebugBreakpointResolution(value);
    case "DebugCommand":
      return isSetMember(DEBUG_COMMANDS, value);
    case "ExecutionSummary":
      return isExecutionSummary(value);
    case "VmEvent":
      return isVmEvent(value);
    case "CodecDocument":
      return isCodecDocument(value);
    case "CodecFormat":
      return isSetMember(CODEC_FORMATS, value);
    case "HostResponse":
      return isHostResponse(value);
    case "HostRequest":
      return isHostRequest(value);
    case "ProgramBundle":
      return isProgramBundle(value);
    case "ProjectDataFile":
      return isProjectDataFile(value);
    case "CompileSourceDescriptor":
      return isCompileSourceDescriptor(value);
    case "SaveDocument":
      return isSaveDocument(value);
    case "AudioCommand":
      return isSetMember(AUDIO_COMMANDS, value);
    case "GraphicsCommand":
      return isSetMember(GRAPHICS_COMMANDS, value);
    case "TextBoxCommand":
      return isSetMember(TEXT_BOX_COMMANDS, value);
    case "HtmlLayoutOperation":
      return isSetMember(HTML_LAYOUT_OPERATIONS, value);
    default:
      return false;
  }
}

function isSaveDocument(value: unknown): value is SaveDocument {
  return (
    isRecord(value) &&
    (value.legacyText === undefined || typeof value.legacyText === "boolean") &&
    isUserCharacterVariables(value.userCharacterVariables) &&
    isI64(value.code) &&
    isI64(value.version) &&
    typeof value.description === "string" &&
    Array.isArray(value.characters) &&
    value.characters.every(
      (entries) => Array.isArray(entries) && entries.every(isSaveEntry),
    ) &&
    Array.isArray(value.variables) &&
    value.variables.every(isSaveEntry)
  );
}

function isUserCharacterVariables(value: unknown): boolean {
  return value === undefined || (
    Array.isArray(value) && value.length <= 1_000_000 &&
    value.every((name) => typeof name === "string" && name.length > 0) &&
    new Set(value).size === value.length
  );
}

function isSaveEntry(value: unknown): value is SaveEntry {
  return isRecord(value) && typeof value.key === "string" && isSavePayload(value.value);
}

function isSavePayload(value: unknown): value is SavePayload {
  if (!isRecord(value)) return false;
  if (value.type !== "legacyIntArray") return value.type !== "sparseIntArrayRange" && value.type !== "sparseStringArrayRange" && isEsavPayload(value);
  const payload = value.value;
  return isRecord(payload) && isU32Array(payload.dimensions) && Array.isArray(payload.rows) &&
    payload.rows.every((chunk) => Array.isArray(chunk) && chunk.every((row) =>
      isRecord(row) && isU32Array(row.coordinates) && Array.isArray(row.values) && row.values.every(isI64Array)));
}

function isEsavEntry(value: unknown): value is EsavEntry {
  return isRecord(value) && typeof value.key === "string" && isEsavPayload(value.value);
}

function isEsavPayload(value: unknown): value is EsavPayload {
  if (!isRecord(value) || typeof value.type !== "string") return false;
  switch (value.type) {
    case "int":
      return isI64(value.value);
    case "string":
    case "xml":
      return typeof value.value === "string";
    case "intArray":
      return (
        isRecord(value.value) &&
        isU32Array(value.value.dimensions) &&
        isI64Array(value.value.values)
      );
    case "sparseIntArray":
    case "sparseIntArrayRange":
      return (
        isRecord(value.value) &&
        isU32Array(value.value.dimensions) &&
        isProtocolField(value.value.default, "i64") &&
        isSparseDefaultRanges(value.value.defaultRanges, value.value.dimensions, "i64", value.type === "sparseIntArrayRange") &&
        isSparseIntArrayValues(value.value.values)
      );
    case "stringArray":
      return (
        isRecord(value.value) &&
        isU32Array(value.value.dimensions) &&
        isStringArray(value.value.values)
      );
    case "sparseStringArray":
    case "sparseStringArrayRange":
      return (
        isRecord(value.value) &&
        isU32Array(value.value.dimensions) &&
        typeof value.value.default === "string" &&
        isSparseDefaultRanges(value.value.defaultRanges, value.value.dimensions, "string", value.type === "sparseStringArrayRange") &&
        isSparseStringArrayValues(value.value.values)
      );
    case "map":
      return (
        Array.isArray(value.value) &&
        value.value.every(
          (entry) =>
            Array.isArray(entry) &&
            entry.length === 2 &&
            typeof entry[0] === "string" &&
            typeof entry[1] === "string",
        )
      );
    case "dataTable":
      return (
        isRecord(value.value) &&
        typeof value.value.schema === "string" &&
        typeof value.value.data === "string"
      );
    default:
      return false;
  }
}

function isSparseDefaultRanges(
  value: unknown,
  dimensions: number[],
  type: "i64" | "string",
  required: boolean,
): boolean {
  if (value === undefined || value === null) return !required;
  return Array.isArray(value) && value.length <= 1_000_000 &&
    dimensions.reduce((length, size) => length * size, 1) * value.length <= 100_000_000 &&
    value.every((range) =>
    isRecord(range) && isU32Array(range.dimensions) &&
    range.dimensions.length === dimensions.length &&
    range.dimensions.every((size, index) => size > 0 && size <= dimensions[index]!) &&
    isProtocolField(range.value, type)
  );
}

function isSparseIntArrayValues(value: unknown): boolean {
  return (
    Array.isArray(value) &&
    value.every(
      (entry) =>
        Array.isArray(entry) &&
        entry.length === 2 &&
        isProtocolField(entry[0], "u32") &&
        isProtocolField(entry[1], "i64"),
    )
  );
}

function isSparseStringArrayValues(value: unknown): boolean {
  return (
    Array.isArray(value) &&
    value.every(
      (entry) =>
        Array.isArray(entry) &&
        entry.length === 2 &&
        isProtocolField(entry[0], "u32") &&
        typeof entry[1] === "string",
    )
  );
}

function isRuntimeFault(value: unknown): value is RuntimeFault {
  return (
    isRecord(value) &&
    typeof value.code === "string" &&
    typeof value.message === "string" &&
    isSpan(value.span) &&
    (value.function === null || typeof value.function === "string") &&
    Array.isArray(value.frames) &&
    value.frames.every(
      (frame) =>
        Array.isArray(frame) &&
        frame.length === 2 &&
        typeof frame[0] === "string" &&
        isSpan(frame[1]),
    ) &&
    (value.variable === null || typeof value.variable === "string") &&
    Array.isArray(value.indices) &&
    value.indices.every((index) => isProtocolField(index, "i64"))
  );
}

function isSpan(value: unknown): boolean {
  return (
    isRecord(value) &&
    isProtocolField(value.source, "u32") &&
    isProtocolField(value.line, "u32") &&
    isProtocolField(value.column, "u32") &&
    isProtocolField(value.length, "u32")
  );
}

function isCodecDocument(value: unknown): value is CodecDocument {
  if (!isRecord(value)) return false;
  if (value.format === "dat" || value.format === "esav") {
    return isEsavDocument(value.document);
  }
  return value.format === "rsav" && isRsavDocument(value.document);
}

function isEsavDocument(value: unknown): value is EsavDocument {
  return (
    isRecord(value) &&
    (value.legacyText === undefined || typeof value.legacyText === "boolean") &&
    isUserCharacterVariables(value.userCharacterVariables) &&
    isU8(value.fileType) &&
    isI64(value.code) &&
    isI64(value.version) &&
    typeof value.description === "string" &&
    Array.isArray(value.characters) &&
    value.characters.every(
      (entries) => Array.isArray(entries) && entries.every(isEsavEntry),
    ) &&
    Array.isArray(value.variables) &&
    value.variables.every(isEsavEntry)
  );
}

function isRsavDocument(value: unknown): value is RsavDocument {
  return (
    isRecord(value) &&
    isU32(value.code) &&
    isU32(value.version) &&
    typeof value.description === "string" &&
    "body" in value &&
    isSupportedMessagePackValue(value.body)
  );
}

function isProjectDataFile(value: unknown): value is ProjectDataFile {
  return (
    isRecord(value) &&
    typeof value.path === "string" &&
    typeof value.text === "string" &&
    (value.layer === undefined || isI32(value.layer))
  );
}

function isCompileSourceDescriptor(value: unknown): value is CompileSourceDescriptor {
  return (
    isRecord(value) &&
    typeof value.path === "string" &&
    isI32(value.layer) &&
    isProtocolField(value.bytes, "u64")
  );
}

function isProgramBundle(value: unknown): value is ProgramBundle {
  return (
    isRecord(value) &&
    value.profile === "emuEe" &&
    (value.debugMode === undefined || typeof value.debugMode === "boolean") &&
    (value.gamebaseVersionDefined === undefined ||
      typeof value.gamebaseVersionDefined === "boolean") &&
    Array.isArray(value.sources) &&
    value.sources.every(isProgramSource) &&
    (value.hotkeySource === undefined || isProgramSource(value.hotkeySource)) &&
    (value.initialVariables === undefined ||
      (Array.isArray(value.initialVariables) && value.initialVariables.every(isBundleVariable))) &&
    (value.renames === undefined ||
      (Array.isArray(value.renames) && value.renames.every(isSourceRename))) &&
    (value.projectConfig === undefined || isProjectConfig(value.projectConfig)) &&
    (value.characterTemplates === undefined ||
      (Array.isArray(value.characterTemplates) &&
        value.characterTemplates.every(isCharacterTemplate))) &&
    (value.indexNames === undefined ||
      (Array.isArray(value.indexNames) && value.indexNames.every(isIndexName))) &&
    (value.extendedData === undefined || isExtendedDataConfig(value.extendedData)) &&
    (value.dataFiles === undefined ||
      (Array.isArray(value.dataFiles) && value.dataFiles.every(isProjectDataFile)))
  );
}

function isProgramSource(value: unknown): value is ProgramSource {
  return (
    isRecord(value) &&
    typeof value.path === "string" &&
    typeof value.text === "string" &&
    isI32(value.layer)
  );
}

function isBundleVariable(value: unknown): value is BundleVariable {
  return (
    isRecord(value) &&
    typeof value.name === "string" &&
    (value.indices === undefined || isNonNegativeI64Array(value.indices)) &&
    (value.value === undefined || isInitialValue(value.value)) &&
    (value.dimensions === undefined || isU32Array(value.dimensions)) &&
    (value.forbidden === undefined || typeof value.forbidden === "boolean")
  );
}

function isInitialValue(value: unknown): boolean {
  return (
    isRecord(value) &&
    ((value.type === "int" && isI64(value.value)) ||
      (value.type === "string" && typeof value.value === "string"))
  );
}

function isSourceRename(value: unknown): value is SourceRename {
  return isRecord(value) && typeof value.key === "string" && typeof value.value === "string";
}

function isProjectConfig(value: unknown): value is ProjectConfig {
  if (!isRecord(value)) return false;
  const colors = [value.foregroundColor, value.backgroundColor, value.focusColor];
  const strings = [
    value.fontName,
    value.moneyLabel,
    value.loadLabel,
    value.drawLineString,
    value.barChar1,
    value.barChar2,
    value.timeupLabel,
    value.titleMenuString0,
    value.titleMenuString1,
  ];
  const integers = [
    value.maxShopItem,
    value.comAbleDefault,
    value.pbandDefault,
    value.relationDefault,
  ];
  return (
    colors.every(isU32) &&
    strings.every((item) => typeof item === "string") &&
    typeof value.moneyFirst === "boolean" &&
    integers.every(isI64) &&
    isI64Array(value.expLevels) &&
    isI64Array(value.palamLevels) &&
    isI64Array(value.stainDefault) &&
    isOptionalBoolean(value.spCharacters) &&
    isOptionalBoolean(value.varsizeErd) &&
    isOptionalBoolean(value.useRename) &&
    isOptionalBoolean(value.useReplace) &&
    isOptionalBoolean(value.useErd) &&
    isOptionalBoolean(value.useSaveFolder) &&
    isOptionalBoolean(value.systemSaveInBinary) &&
    isOptionalBoolean(value.systemSaveInUtf8) &&
    isOptionalBoolean(value.allowLongInputByMouse) &&
    (value.eastAsianLanguage === undefined ||
      value.eastAsianLanguage === "JAPANESE" ||
      value.eastAsianLanguage === "KOREAN" ||
      value.eastAsianLanguage === "CHINESE_HANS" ||
      value.eastAsianLanguage === "CHINESE_HANT") &&
    (value.validExtensions === undefined || isStringArray(value.validExtensions))
  );
}

function isCharacterTemplate(value: unknown): value is CharacterTemplate {
  return (
    isRecord(value) &&
    isI64(value.no) &&
    isI64(value.csvNo) &&
    isOptionalBoolean(value.special) &&
    Array.isArray(value.values) &&
    value.values.every(isBundleVariable)
  );
}

function isIndexName(value: unknown): value is IndexName {
  return (
    isRecord(value) &&
    typeof value.variable === "string" &&
    isU32(value.dimension) &&
    typeof value.name === "string" &&
    isI64(value.index) &&
    (value.source === undefined || typeof value.source === "string")
  );
}

function isExtendedDataConfig(value: unknown): value is ExtendedDataConfig {
  return (
    isRecord(value) &&
    [
      value.saveMaps,
      value.globalMaps,
      value.staticMaps,
      value.saveXmls,
      value.globalXmls,
      value.staticXmls,
      value.saveDataTables,
      value.globalDataTables,
      value.staticDataTables,
    ].every(isStringArray)
  );
}

function isOptionalBoolean(value: unknown): boolean {
  return value === undefined || typeof value === "boolean";
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function isI64Array(value: unknown): value is (bigint | number)[] {
  return Array.isArray(value) && value.every(isI64);
}

function isNonNegativeI64Array(value: unknown): value is (bigint | number)[] {
  return Array.isArray(value) && value.every((item) => isI64(item) && BigInt(item) >= 0n);
}

function isU32Array(value: unknown): value is number[] {
  return Array.isArray(value) && value.every(isU32);
}

function isU8(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xff;
}

function isU32(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isInteger(value: unknown): value is bigint | number {
  return typeof value === "bigint" || (typeof value === "number" && Number.isSafeInteger(value));
}

function isI64(value: unknown): value is bigint | number {
  return isIntegerRange(value, -(1n << 63n), (1n << 63n) - 1n);
}

function isIntegerRange(value: unknown, minimum: bigint, maximum: bigint): boolean {
  return isInteger(value) && BigInt(value) >= minimum && BigInt(value) <= maximum;
}

function isI32(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isInteger(value) &&
    value >= -0x8000_0000 &&
    value <= 0x7fff_ffff
  );
}

function isSupportedMessagePackValue(root: unknown): boolean {
  const pending: Array<{ value: unknown; exit: boolean }> = [{ value: root, exit: false }];
  const ancestors = new Set<object>();
  while (pending.length) {
    const entry = pending.pop()!;
    const value = entry.value;
    if (entry.exit) {
      ancestors.delete(value as object);
      continue;
    }
    if (typeof value === "bigint") {
      if (value < -(1n << 63n) || value > (1n << 64n) - 1n) return false;
      continue;
    }
    if (typeof value === "number") {
      if (Number.isInteger(value) && !Number.isSafeInteger(value)) return false;
      continue;
    }
    if (value instanceof Date) {
      if (!Number.isFinite(value.getTime())) return false;
      continue;
    }
    if (
      value === null ||
      typeof value !== "object" ||
      value instanceof ArrayBuffer ||
      ArrayBuffer.isView(value)
    ) continue;
    if (ancestors.has(value)) return false;
    if (value instanceof Map) return false;
    ancestors.add(value);
    pending.push({ value, exit: true });
    const keys = Object.keys(value);
    if (keys.some((key) => key === "__proto__" || hasIsolatedSurrogate(key))) return false;
    const children = keys.map((key) => (value as Record<string, unknown>)[key]);
    for (let index = children.length - 1; index >= 0; index -= 1) {
      pending.push({ value: children[index], exit: false });
    }
  }
  return true;
}

function isSetMember<T>(values: ReadonlySet<T>, value: unknown): value is T {
  return values.has(value as T);
}
