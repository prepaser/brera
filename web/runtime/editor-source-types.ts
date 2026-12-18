import type { ProgramBundle, ProgramSource } from "./protocol.js";
import type { FileProvider } from "./provider.js";

export interface SourceWriteReceipt {
  readonly provider: FileProvider;
  readonly path: string;
  readonly digest: string;
}

export interface EditorSourceMetadata {
  readonly path: string;
  readonly layer: number;
}

export interface EditorSourceReader {
  readonly length: number;
  readonly metadata: readonly EditorSourceMetadata[];
  read(index: number, signal?: AbortSignal): Promise<ProgramSource>;
  readAll(signal?: AbortSignal): Promise<ProgramSource[]>;
  close(): Promise<void>;
}

export interface EditorSourceTarget {
  readonly label: string;
  readonly writable: boolean;
  readonly lastWrite?: SourceWriteReceipt | null;
  validate?(signal?: AbortSignal): Promise<void>;
  write(text: string, signal?: AbortSignal): Promise<void | { readonly committed: true }>;
}

export interface SourceWorkspace {
  readonly targets: readonly EditorSourceTarget[];
  build(raw: readonly ProgramSource[]): ProgramBundle;
}

export interface EditorSourceWorkspace extends SourceWorkspace {
  createRawReader(raw: readonly ProgramSource[], memory: readonly ProgramSource[], signal?: AbortSignal): Promise<EditorSourceReader>;
  readonly raw?: readonly ProgramSource[];
  readonly rawMetadata?: readonly EditorSourceMetadata[];
  readonly rawReader?: EditorSourceReader;
  readonly rawIndexes?: readonly number[];
  readonly rawOnlyIndexes?: readonly number[];
}

export interface SourceOperationWorkspace extends SourceWorkspace {
  readonly raw: readonly ProgramSource[];
}
