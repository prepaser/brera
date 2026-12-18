import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/runtime-macro-skip-control-test.mjs";
await build({
  stdin: {
    contents: [
      'export { createRuntimeController, clearRuntimeMacroMessageSkip } from "./web/runtime/controller.ts";',
      'export { PROTOCOL_VERSION, decodePacket, encodePacket } from "./web/runtime/protocol.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "runtime-macro-skip-control-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  define: { __BRERA_CORE_HASH__: '"runtime-macro-skip-control-test"' },
  outfile: bundle,
});

const api = await import(new URL(`file://${process.cwd()}/${bundle}?${Date.now()}`));
const requests = [];
const previousWorker = globalThis.Worker;
globalThis.Worker = class {
  constructor() {
    queueMicrotask(() => this.onmessage?.({
      data: { type: "workerReady", protocol: api.PROTOCOL_VERSION },
    }));
  }
  postMessage(message) {
    const request = api.decodePacket(message.packet).request;
    requests.push(request);
    const response = api.encodePacket({ type: "empty" });
    queueMicrotask(() => this.onmessage?.({
      data: {
        id: message.id,
        packet: response.buffer.slice(
          response.byteOffset,
          response.byteOffset + response.byteLength,
        ),
      },
    }));
  }
  terminate() {}
};

try {
  const runtime = api.createRuntimeController({ workerSource: "void 0" });
  await api.clearRuntimeMacroMessageSkip(runtime);
  assert.deepEqual(requests, [{ type: "clearMacroMessageSkip" }]);
  await runtime.dispose();
  console.log("runtime macro skip control ok");
} finally {
  if (previousWorker === undefined) delete globalThis.Worker;
  else globalThis.Worker = previousWorker;
}
