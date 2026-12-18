import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/provider-overlay-cancellation-test.mjs";
await build({
  stdin: {
    contents: `export { OverlayFileProvider } from "./web/runtime/provider.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "provider-overlay-cancellation-test-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile,
});

const { OverlayFileProvider } = await import(`../${outfile}?${Date.now()}`);
globalThis.indexedDB = { open() { return {}; } };

const base = {
  kind: "local",
  capabilities: { list: true, read: true, write: true, delete: true },
  identity: "cancellation-base",
  writable: true,
  async list() { return []; },
  async readFile() { return null; },
  async writeFile() {},
  async writeFileIfUnchanged() { return true; },
  async writeFileIfMissing() { return true; },
  async deleteFileIfUnchanged() { return true; },
  async deleteFile() {},
};
const extension = {
  ...base,
  identity: "cancellation-extension",
  writable: false,
  capabilities: { list: true, read: true, write: false, delete: false },
};
const provider = new OverlayFileProvider(base, extension, "cancellation");

const operations = [
  (signal) => provider.list("", signal),
  (signal) => provider.readFile("missing", signal),
  (signal) => provider.captureFileRevision(["missing"], { signal }),
  (signal) => provider.readFileForWrite("missing", signal),
  (signal) => provider.writeFile("missing", Uint8Array.of(1), signal),
  (signal) => provider.writeFileAtomic("missing", Uint8Array.of(1), signal),
  (signal) => provider.restoreFileIfOwned("missing", Uint8Array.of(1), Uint8Array.of(2), signal),
  (signal) => provider.deleteFile("missing", signal),
  (signal) => provider.writeFileIfUnchanged?.("missing", Uint8Array.of(1), Uint8Array.of(2), signal),
  (signal) => provider.writeFileIfMissing?.("missing", Uint8Array.of(1), signal),
  (signal) => provider.deleteFileIfUnchanged?.("missing", Uint8Array.of(1), signal),
];

for (const operation of operations) {
  const controller = new AbortController();
  const pending = operation(controller.signal);
  setImmediate(() => controller.abort(new Error("cancelled")));
  await assert.rejects(pending, /cancelled/);
}

console.log("provider overlay cancellation checks passed");
