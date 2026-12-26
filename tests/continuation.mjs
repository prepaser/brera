import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/continuation-test.mjs";
await build({
  stdin: {
    contents: 'export * from "./web/runtime/continuation.ts"; export { encodePacket } from "./web/runtime/protocol.ts";',
    resolveDir: process.cwd(),
    sourcefile: "continuation-test-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});

const {
  MAX_QUICK_SAVE_BYTES,
  decodeQuickContinuation,
  decodeQuickContinuationView,
  encodeQuickContinuation,
  encodePacket,
} = await import(`${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`);
const consoleSnapshot = {
  version: 1,
  columns: 80,
  maxLog: 2000,
  nextButtonGroup: 1,
  nextId: 1,
  history: [],
  open: [],
  redraw: true,
  style: 0,
  noBreak: false,
  alignment: "LEFT",
  pendingChoices: [],
  activeChoiceGeneration: null,
  choicesClickable: false,
  temporaryLineId: null,
  island: null,
};
const encoded = await encodeQuickContinuation(new Uint8Array([1, 2, 3]), consoleSnapshot, "a".repeat(64), "project", {
  files: [{ key: "save.dat", path: "SAVE.DAT", data: Uint8Array.of(4) }],
  deleted: ["gone.dat"],
});
assert.deepEqual(encoded, encodePacket({
  kind: "brera-quick-continuation",
  version: 1,
  runtime: Uint8Array.of(1, 2, 3),
  console: consoleSnapshot,
  fingerprint: "project",
  scope: "a".repeat(64),
  memoryOverlay: { files: [{ key: "save.dat", path: "SAVE.DAT", data: Uint8Array.of(4) }], deleted: ["gone.dat"] },
}));
const decoded = decodeQuickContinuation(encoded);
assert.deepEqual([...decoded.runtime], [1, 2, 3]);
assert.equal(decoded.version, 1);
assert.equal(decoded.scope, "a".repeat(64));
assert.deepEqual(decoded.memoryOverlay, {
  files: [{ key: "save.dat", path: "SAVE.DAT", data: Uint8Array.of(4) }],
  deleted: ["gone.dat"],
});
decoded.memoryOverlay.files[0].data[0] = 9;
assert.deepEqual(
  decodeQuickContinuation(encoded).memoryOverlay.files[0].data,
  Uint8Array.of(4),
);
const unicodeContinuation = await encodeQuickContinuation(Uint8Array.of(1), consoleSnapshot, "a".repeat(64), undefined, {
  files: [
    { key: "İ.txt", path: "İ.txt", data: Uint8Array.of(1) },
    { key: "i\u0307.txt", path: "i\u0307.txt", data: Uint8Array.of(2) },
  ],
  deleted: [],
});
assert.equal(decodeQuickContinuation(unicodeContinuation).memoryOverlay.files.length, 2);
const largeOverlay = { files: [{ key: "large.dat", path: "large.dat", data: new Uint8Array(3 * 1024 * 1024).fill(42) }], deleted: [] };
const largeSnapshot = { ...consoleSnapshot, history: [{ text: "😀".repeat(40_000) + "\ud800" }] };
const largeEncoded = await encodeQuickContinuation(Uint8Array.of(2), largeSnapshot, "a".repeat(64), undefined, largeOverlay);
assert.deepEqual(largeEncoded, encodePacket({
  kind: "brera-quick-continuation", version: 1, runtime: Uint8Array.of(2),
  console: largeSnapshot, scope: "a".repeat(64), memoryOverlay: largeOverlay,
}));
const binary = new Uint8Array(3 * 1024 * 1024 + 16).fill(31);
const runtimeView = binary.subarray(3, 1024 * 1024 + 3);
const fileView = binary.subarray(1024 * 1024 + 5, 3 * 1024 * 1024 + 5);
const borrowedOverlay = { files: [{ key: "sav/a.sav", path: "sav/a.sav", data: fileView }], deleted: [] };
const borrowed = await encodeQuickContinuation(runtimeView, largeSnapshot, "a".repeat(64), undefined,
  borrowedOverlay, undefined, undefined, new Set([binary.buffer]));
assert.deepEqual(borrowed, encodePacket({
  kind: "brera-quick-continuation", version: 1, runtime: runtimeView,
  console: largeSnapshot, scope: "a".repeat(64), memoryOverlay: borrowedOverlay,
}));
binary.fill(99);
const viewed = decodeQuickContinuationView(borrowed);
assert.equal(viewed.runtime[0], 31);
assert.equal(viewed.memoryOverlay.files[0].data[0], 31);
assert.equal(viewed.memoryOverlay.files[0].data.buffer, borrowed.buffer);

const controller = new AbortController();
controller.abort();
await assert.rejects(() => encodeQuickContinuation(Uint8Array.of(1), consoleSnapshot, "a".repeat(64), undefined, undefined, undefined, controller.signal), /abort/i);
const interrupted = new AbortController();
const pending = encodeQuickContinuation(runtimeView, largeSnapshot, "a".repeat(64), undefined,
  borrowedOverlay, undefined, interrupted.signal, new Set([binary.buffer]));
interrupted.abort();
await assert.rejects(pending, /abort/i);
assert.throws(() => decodeQuickContinuation(encodePacket({
  kind: "brera-quick-continuation", version: 2, runtime: Uint8Array.of(1), console: consoleSnapshot,
  scope: "a".repeat(64), memoryOverlay: { files: [], deleted: [] },
})), /invalid quick continuation/);
assert.throws(() => decodeQuickContinuation(encodePacket(null)), /invalid quick continuation/);
await assert.rejects(
  () => encodeQuickContinuation(Uint8Array.of(1), consoleSnapshot, "a".repeat(64), undefined, {
    files: [{ key: "../escape", path: "../escape", data: Uint8Array.of(1) }],
    deleted: [],
  }),
  /invalid quick memory overlay/,
);
await assert.rejects(
  () => encodeQuickContinuation(Uint8Array.of(1), consoleSnapshot),
  /invalid quick continuation scope/,
);
assert.throws(
  () => decodeQuickContinuation(encodePacket({
    kind: "brera-quick-continuation",
    version: 1,
    runtime: Uint8Array.of(1),
    console: consoleSnapshot,
    scope: "not-a-scope",
    memoryOverlay: {
      files: [{ key: "save.dat", path: "SAVE.DAT", data: Uint8Array.of(1) }],
      deleted: ["save.dat"],
    },
  })),
  /invalid quick continuation/,
);
assert.throws(
  () => decodeQuickContinuation(new Uint8Array(MAX_QUICK_SAVE_BYTES + 1)),
  /quick save exceeds/,
);

console.log("continuation ok");
