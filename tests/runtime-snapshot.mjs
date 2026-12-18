import assert from "node:assert/strict";
import { mkdir, rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-runtime-snapshot-test-");
try {
  await mkdir(directory, { recursive: true });
  const output = join(directory, "runtime-snapshot.mjs");
  await build({
    stdin: {
      contents: [
        'export { decodeRuntimeSnapshot } from "./web/runtime/runtime-snapshot.ts";',
        'export { encodePacket } from "./web/runtime/protocol.ts";',
      ].join("\n"),
      resolveDir: process.cwd(),
      sourcefile: "runtime-snapshot-test-entry.ts",
    },
    outfile: output,
    bundle: true,
    format: "esm",
    platform: "node",
    target: "es2023",
  });
  const { decodeRuntimeSnapshot, encodePacket } = await import(pathToFileURL(output));
  const envelope = {
    kind: "brera-runtime-snapshot", version: 1, runtime: Uint8Array.of(1, 2, 3),
    inputTimeoutRemaining: 20, timePoint: 1n, async: { nextHandle: 1, tasks: [] },
  };
  assert.deepEqual(decodeRuntimeSnapshot(encodePacket(envelope)), {
    runtime: envelope.runtime, async: envelope.async, inputTimeoutRemaining: 20, timePoint: 1n,
  });
  const { timePoint: _timePoint, ...earlierEnvelope } = envelope;
  assert.equal(decodeRuntimeSnapshot(encodePacket(earlierEnvelope)).timePoint, null);
  assert.throws(() => decodeRuntimeSnapshot(encodePacket({ ...envelope, version: 2 })), /invalid runtime snapshot/);
  assert.throws(() => decodeRuntimeSnapshot(encodePacket({ ...envelope, timePoint: null })), /invalid runtime snapshot/);
  assert.throws(() => decodeRuntimeSnapshot(encodePacket({ ...envelope, timePoint: 1n << 63n })), /invalid runtime snapshot/);
  assert.throws(() => decodeRuntimeSnapshot(Uint8Array.of(1, 2, 3)), /invalid runtime snapshot/);

} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("runtime snapshot ok");
