import { createCompileSourceSession, createReferencedCompileSourceSession } from "./compile-source-store.js";
import type { EditorSourceReader } from "./editor-source-types.js";
import type { ProgramSource } from "./protocol.js";
import { abortableHostWait } from "./runtime-helpers.js";

const READ_BATCH_FILES = 8;
const READ_BATCH_BYTES = 16 * 1024 * 1024;

export async function createEditorSourceReader(
  sources: readonly ProgramSource[],
  signal?: AbortSignal,
  options: { readonly retainedSources?: boolean } = {},
): Promise<EditorSourceReader> {
  const metadata = sources.map(({ path, layer }) => ({ path, layer }));
  const sizes = sources.map(({ text }) => text.length * 2);
  const texts = sources.map(({ text }) => text);
  const session = options.retainedSources
    ? createReferencedCompileSourceSession(texts, signal)
    : await createCompileSourceSession(texts, { ...(signal ? { signal } : {}), preferMemory: true });
  const read = async (index: number, requestSignal?: AbortSignal): Promise<ProgramSource> => {
    requestSignal?.throwIfAborted();
    const source = metadata[index];
    if (!source) throw new Error("editor source index is out of bounds");
    const text = await abortableHostWait(session.read(index, requestSignal), requestSignal);
    requestSignal?.throwIfAborted();
    return { ...source, text };
  };
  return {
    length: metadata.length,
    metadata,
    read,
    async readAll(requestSignal) {
      const result = new Array<ProgramSource>(metadata.length);
      let index = 0;
      while (index < metadata.length) {
        const start = index;
        let bytes = 0;
        while (index < metadata.length && index - start < READ_BATCH_FILES) {
          const size = sizes[index]!;
          if (index > start && bytes + size > READ_BATCH_BYTES) break;
          bytes += size;
          index += 1;
        }
        const batch = await Promise.all(Array.from({ length: index - start }, (_, offset) => read(start + offset, requestSignal)));
        for (let offset = 0; offset < batch.length; offset += 1) result[start + offset] = batch[offset]!;
      }
      return result;
    },
    close: () => session.delete(),
  };
}
