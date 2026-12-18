declare const __BRERA_CORE_HASH__: string;

declare module "@brera/wasm" {
  export default function init(
    module: BufferSource | WebAssembly.Module | { module_or_path: BufferSource | WebAssembly.Module },
  ): Promise<unknown>;

  export class Runtime {
    constructor();
    ready(): Uint8Array;
    dispatch(bytes: Uint8Array): Uint8Array;
    compile_source(index: number, text: string): Uint8Array;
    free(): void;
  }
}
