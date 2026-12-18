import {
  createRuntimeController,
  type RuntimeController,
  type RuntimeOptions,
} from "./controller.js";
import type {
  CodecDocument,
  CodecFormat,
  EsavDocument,
  RsavDocument,
} from "./protocol.js";
import { WorkerTransport } from "./transport.js";

export interface CodecOptions {
  compressed?: boolean;
}

export interface SaveCodec<T> {
  decode(data: BufferSource): Promise<T>;
  encode(document: T, options?: CodecOptions): Promise<Uint8Array>;
}

export interface BreraApi {
  readonly apiVersion: 1;
  createRuntime(options?: RuntimeOptions): Promise<RuntimeController>;
  readonly codecs: {
    readonly dat: SaveCodec<EsavDocument>;
    readonly esav: SaveCodec<EsavDocument>;
    readonly rsav: SaveCodec<RsavDocument>;
  };
}

let codecTransport: WorkerTransport | null = null;

function transport(): WorkerTransport {
  if (codecTransport?.failed) codecTransport = null;
  return (codecTransport ??= new WorkerTransport());
}

function codec<T>(
  format: CodecFormat,
  wrap: (document: T) => CodecDocument,
): SaveCodec<T> {
  return Object.freeze({
    async decode(data: BufferSource): Promise<T> {
      const response = await transport().request({
        type: "codecDecode",
        format,
        data: bytes(data),
      });
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "codecDocument") {
        throw new Error(`unexpected response ${response.type}`);
      }
      if (response.document.format !== format) {
        throw new Error(`codec returned ${response.document.format} for ${format}`);
      }
      return response.document.document as T;
    },
    async encode(document: T, options: CodecOptions = {}): Promise<Uint8Array> {
      const response = await transport().request({
        type: "codecEncode",
        document: wrap(document),
        compressed: options.compressed ?? true,
      });
      if (response.type === "error") throw new Error(response.message);
      if (response.type !== "bytes") throw new Error(`unexpected response ${response.type}`);
      return response.data;
    },
  });
}

const dat = codec<EsavDocument>("dat", (document) => ({ format: "dat", document }));
const esav = codec<EsavDocument>("esav", (document) => ({ format: "esav", document }));
const rsav = codec<RsavDocument>("rsav", (document) => ({ format: "rsav", document }));

export const api: BreraApi = Object.freeze({
  apiVersion: 1,
  async createRuntime(options = {}) {
    return createRuntimeController(options);
  },
  codecs: Object.freeze({
    dat,
    esav,
    rsav,
  }),
});

function bytes(data: BufferSource): Uint8Array {
  if (!ArrayBuffer.isView(data)) return new Uint8Array(data);
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
}
