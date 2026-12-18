import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
await build({
  stdin: {
    contents: 'export * from "./web/runtime/compile-source-store.ts"; export { createEphemeralCompileSourceSession } from "./web/runtime/compile-source-blob.ts"; export { COMPILE_SOURCE_CHUNK_BYTES } from "./web/runtime/compile-source-transfer.ts"; export { createEditorSourceReader } from "./web/runtime/editor-source-reader.ts";',
    resolveDir: process.cwd(),
    sourcefile: "compile-source-store-test.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: "build/runtime/compile-source-store-test.mjs",
});

const indexedDb = globalThis.indexedDB;
globalThis.indexedDB = undefined;
try {
  const { createCompileSourceSession, createEphemeralCompileSourceSession, createEditorSourceReader, COMPILE_SOURCE_MEMORY_LIMIT, COMPILE_SOURCE_CHUNK_BYTES } = await import(
    `../build/runtime/compile-source-store-test.mjs?${Date.now()}`,
  );
  const sources = ["before\uD800after", "", "\uDC00" + "x".repeat(32)];
  const session = await createCompileSourceSession(sources);
  assert.equal(session.persistent, false);
  assert.equal(session.length, sources.length);
  assert.equal(await session.read(0), sources[0]);
  const chunk = await session.readChunk(0, 0);
  assert.equal(chunk.codeUnits, sources[0].length);
  assert.deepEqual([...new Uint8Array(chunk.data)].slice(0, 4), [98, 0, 101, 0]);
  assert.equal(await session.read(1), "");
  await session.close();
  await assert.rejects(session.read(0), /closed/);
  const unitsPerChunk = COMPILE_SOURCE_CHUNK_BYTES / 2;
  const boundary = "x".repeat(unitsPerChunk - 1) + "\uD800\uDC00tail\uDC00";
  const ephemeral = await createEphemeralCompileSourceSession("ephemeral", [boundary, "small"]);
  assert.equal(ephemeral.persistent, false);
  assert.equal(await ephemeral.read(0), boundary);
  assert.equal((await ephemeral.readChunk(0, COMPILE_SOURCE_CHUNK_BYTES)).data.byteLength, 12);
  assert.equal((await ephemeral.readAhead(0)).length, 1);
  {
    const abortRead = new AbortController();
    let reads = 0;
    let releaseRead;
    let startRead;
    const readGate = new Promise((resolve) => { releaseRead = resolve; });
    const readStarted = new Promise((resolve) => { startRead = resolve; });
    const originalArrayBuffer = Blob.prototype.arrayBuffer;
    Blob.prototype.arrayBuffer = function () {
      reads += 1;
      if (reads !== 1) return originalArrayBuffer.call(this);
      startRead();
      return readGate.then(() => originalArrayBuffer.call(this));
    };
    try {
      const cancelledRead = ephemeral.read(0, abortRead.signal);
      await readStarted;
      assert.equal(await ephemeral.read(1), "small");
      abortRead.abort();
      releaseRead();
      await assert.rejects(cancelledRead, { name: "AbortError" });
      assert.equal(reads, 2);
    } finally {
      Blob.prototype.arrayBuffer = originalArrayBuffer;
    }
  }
  await ephemeral.close();
  await assert.rejects(ephemeral.read(0), /closed/);
  const abort = new AbortController();
  const pendingAbort = createEphemeralCompileSourceSession("aborted", ["x".repeat(COMPILE_SOURCE_CHUNK_BYTES)], abort.signal);
  abort.abort();
  await assert.rejects(pendingAbort, { name: "AbortError" });
  const large = "x".repeat(COMPILE_SOURCE_MEMORY_LIMIT / 2 + 1);
  const abortFallback = new AbortController();
  const pendingFallback = createCompileSourceSession([large], { signal: abortFallback.signal });
  abortFallback.abort();
  await assert.rejects(pendingFallback, { name: "AbortError" });
  const fallback = await createCompileSourceSession([large]);
  assert.equal(fallback.persistent, false);
  assert.equal((await fallback.readChunk(0, COMPILE_SOURCE_MEMORY_LIMIT)).data.byteLength, 2);
  await fallback.close();
  await assert.rejects(fallback.read(0), /closed/);
  const retained = [{ path: "ERB/LARGE.ERB", layer: 0, text: large }];
  const reader = await createEditorSourceReader(retained, undefined, { retainedSources: true });
  retained[0].text = "changed";
  assert.deepEqual(reader.metadata, [{ path: "ERB/LARGE.ERB", layer: 0 }]);
  assert.equal((await reader.read(0)).text, large);
  await reader.close();
  await assert.rejects(reader.read(0), /closed/);
  const entries = Array.from({ length: 19 }, (_, index) => ({ path: `ERB/${index}.ERB`, layer: index, text: index === 9 ? boundary : `source-${index}` }));
  const batchReader = await createEditorSourceReader(entries);
  assert.deepEqual(await batchReader.readAll(), entries);
  const cancelled = new AbortController();
  cancelled.abort();
  await assert.rejects(batchReader.readAll(cancelled.signal), { name: "AbortError" });
  await batchReader.close();
} finally {
  globalThis.indexedDB = indexedDb;
}

console.log("compile source store ok");
