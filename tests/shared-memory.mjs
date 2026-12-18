import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { Worker } from "node:worker_threads";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/shared-memory-test.mjs";
await build({
  entryPoints: ["web/runtime/shared-memory.ts"],
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
});
const { SharedMemoryStore } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);

const sharedMemoryDescriptor = Object.getOwnPropertyDescriptor(
  globalThis,
  "SharedArrayBuffer",
);
Object.defineProperty(globalThis, "SharedArrayBuffer", {
  configurable: true,
  value: undefined,
});
const unavailable = new SharedMemoryStore();
assert.equal(unavailable.perform({ kind: "sharedMemoryAvailable" }, true).value, 0);
assert.equal(
  unavailable.perform(
    { kind: "sharedMemoryAllocate", size: 1, elementType: "i32" },
    true,
  ).type,
  "error",
);
Object.defineProperty(globalThis, "SharedArrayBuffer", sharedMemoryDescriptor);

const replayStore = new SharedMemoryStore();
replayStore.restoreNextHandle(0xffff_ffff);
const last = replayStore.perform({ kind: "sharedMemoryAllocate", size: 1, elementType: "i32" }, true);
assert.equal(last.value, 0xffff_ffff);
assert.equal(replayStore.nextHandle, 1);
assert.throws(() => replayStore.restoreNextHandle(1), /invalid shared memory handle state/);
replayStore.perform({ kind: "sharedMemoryFree", handle: last.value }, true);
replayStore.restoreNextHandle(42);
assert.equal(replayStore.perform({ kind: "sharedMemoryAllocate", size: 1, elementType: "i32" }, true).value, 42);
assert.throws(() => new SharedMemoryStore().restoreNextHandle(0), /invalid shared memory handle state/);

const store = new SharedMemoryStore();
assert.equal(store.perform({ kind: "sharedMemoryAvailable" }, true).value, 1);
const allocated = store.perform(
  { kind: "sharedMemoryAllocate", size: 4, elementType: "i32" },
  true,
);
assert.equal(allocated.type, "integer");
const handle = allocated.value;
assert.equal(store.perform({ kind: "sharedMemorySize", handle }, true).value, 4);
assert.equal(
  store.perform(
    { kind: "sharedMemoryWrite", handle, index: 0, value: 0xffff_ffffn, raw: false },
    true,
  ).value,
  -1,
);
assert.equal(
  store.perform({ kind: "sharedMemoryAdd", handle, index: 0, value: 2n }, true).value,
  1,
);
assert.equal(
  store.perform(
    { kind: "sharedMemoryCompareExchange", handle, index: 0, expected: 1n, value: 7n },
    true,
  ).value,
  1,
);
assert.equal(
  store.perform({ kind: "sharedMemoryRead", handle, index: 0, raw: true }, true).value,
  7,
);

const peer = new SharedMemoryStore();
peer.sync(store.descriptors());
assert.equal(
  peer.perform({ kind: "sharedMemoryRead", handle, index: 0, raw: false }, false).value,
  7,
);
assert.equal(
  peer.perform(
    { kind: "sharedMemoryWrite", handle, index: 1, value: 9n, raw: false },
    false,
  ).value,
  9,
);
assert.equal(
  store.perform({ kind: "sharedMemoryRead", handle, index: 1, raw: false }, true).value,
  9,
);

const control = new SharedArrayBuffer(4);
const managed = new SharedMemoryStore(4);
const request = { kind: "sharedMemoryAllocate", size: 1, elementType: "i32" };
const allocation = managed.manage(request);
assert.equal(allocation.response.type, "integer");
const managedPeer = new SharedMemoryStore(4);
managedPeer.applyChange(allocation.change);
assert.equal(managedPeer.perform({ kind: "sharedMemorySize", handle: allocation.response.value }, false).value, 1);
assert.throws(() => managedPeer.applyChange(allocation.change), /duplicate shared memory handle/);
assert.equal(allocation.undo(), true);
assert.equal(managed.size, 0);
const retained = managed.manage(request).response.value;
managed.perform({ kind: "sharedMemoryWrite", handle: retained, index: 0, value: 17, raw: false }, false);
managedPeer.sync(managed.descriptors());
const released = managed.manage({ kind: "sharedMemoryFree", handle: retained });
managedPeer.applyChange(released.change);
assert.equal(managedPeer.size, 0);
assert.throws(() => managedPeer.applyChange(released.change), /invalid shared memory handle/);
assert.equal(released.undo(), true);
assert.deepEqual(managed.perform({ kind: "sharedMemoryRead", handle: retained, index: 0, raw: false }, false), { type: "integer", value: 17 });
assert.equal(managed.manage(request).response.type, "error");
const cleared = managed.manage({ kind: "sharedMemoryFree", handle: retained });
managed.clear();
assert.equal(cleared.undo(), false);
assert.equal(managed.size, 0);
const writer = new Worker(`
  const { parentPort, workerData } = require("node:worker_threads");
  const view = new Int32Array(workerData.buffer);
  const control = new Int32Array(workerData.control);
  parentPort.postMessage("ready");
  while (Atomics.load(control, 0) === 0) Atomics.store(view, 0, 31337);
`, { eval: true, workerData: { buffer: store.descriptors()[0].buffer, control } });
try {
  await new Promise((resolve, reject) => {
    writer.once("message", resolve);
    writer.once("error", reject);
  });
  for (let index = 0; index < 100_000; index += 1) {
    assert.equal(store.perform(
      { kind: "sharedMemoryWrite", handle, index: 0, value: 4242n, raw: false },
      true,
    ).value, 4242);
  }
} finally {
  Atomics.store(new Int32Array(control), 0, 1);
  await writer.terminate();
}

assert.equal(
  store.perform({ kind: "sharedMemoryRead", handle, index: 4, raw: false }, true).type,
  "error",
);
assert.equal(
  peer.perform({ kind: "sharedMemoryAllocate", size: 1, elementType: "i32" }, false).type,
  "error",
);

const float = store.perform(
  { kind: "sharedMemoryAllocate", size: 1, elementType: "f64" },
  true,
);
assert.equal(float.type, "integer");
assert.equal(
  store.perform(
    { kind: "sharedMemoryWrite", handle: float.value, index: 0, value: 12n, raw: false },
    true,
  ).value,
  12n,
);
const floatEntry = store.descriptors().find(({ handle: value }) => value === float.value);
assert.ok(floatEntry);
const floatView = new Float64Array(floatEntry.buffer);
const i64Min = -(1n << 63n);
const i64Max = (1n << 63n) - 1n;
for (const raw of [false, true]) {
  assert.equal(
    store.perform(
      { kind: "sharedMemoryWrite", handle: float.value, index: 0, value: i64Max, raw },
      true,
    ).value,
    i64Max,
  );
  assert.equal(
    store.perform({ kind: "sharedMemoryRead", handle: float.value, index: 0, raw }, true).value,
    i64Max,
  );
  assert.equal(
    store.perform(
      { kind: "sharedMemoryWrite", handle: float.value, index: 0, value: i64Min, raw },
      true,
    ).value,
    i64Min,
  );
  assert.equal(
    store.perform({ kind: "sharedMemoryRead", handle: float.value, index: 0, raw }, true).value,
    i64Min,
  );
}
for (const [value, expected] of [
  [Infinity, i64Max],
  [-Infinity, i64Min],
  [NaN, 0n],
]) {
  floatView[0] = value;
  for (const raw of [false, true]) {
    assert.equal(
      store.perform({ kind: "sharedMemoryRead", handle: float.value, index: 0, raw }, true).value,
      expected,
    );
  }
}
assert.equal(
  store.perform({ kind: "sharedMemoryAdd", handle: float.value, index: 0, value: 1n }, true)
    .type,
  "error",
);
assert.equal(store.perform({ kind: "sharedMemoryFree", handle }, true).value, 1);
assert.equal(store.perform({ kind: "sharedMemorySize", handle }, true).type, "error");

const limited = new SharedMemoryStore(16);
const full = limited.perform(
  { kind: "sharedMemoryAllocate", size: 4, elementType: "i32" },
  true,
);
assert.equal(full.type, "integer");
assert.equal(
  limited.perform(
    { kind: "sharedMemoryAllocate", size: 1, elementType: "i32" },
    true,
  ).type,
  "error",
);
assert.equal(
  limited.perform({ kind: "sharedMemoryFree", handle: full.value }, true).value,
  1,
);
assert.equal(
  limited.perform(
    { kind: "sharedMemoryAllocate", size: 2, elementType: "f64" },
    true,
  ).type,
  "integer",
);
limited.clear();
assert.equal(
  limited.perform(
    { kind: "sharedMemoryAllocate", size: 4, elementType: "i32" },
    true,
  ).type,
  "integer",
);

const synced = new SharedMemoryStore(8);
synced.sync([
  { handle: 1, elementType: "i32", buffer: new SharedArrayBuffer(4) },
  { handle: 2, elementType: "u32", buffer: new SharedArrayBuffer(4) },
]);
assert.equal(synced.perform({ kind: "sharedMemorySize", handle: 2 }, true).value, 1);
assert.throws(
  () => synced.sync([
    { handle: 3, elementType: "i32", buffer: new SharedArrayBuffer(12) },
  ]),
  /exceeds 8 bytes/,
);
assert.equal(synced.perform({ kind: "sharedMemorySize", handle: 2 }, true).value, 1);
assert.throws(
  () => synced.sync([
    { handle: 3, elementType: "i32", buffer: new SharedArrayBuffer(4) },
    { handle: 3, elementType: "i32", buffer: new SharedArrayBuffer(4) },
  ]),
  /duplicate shared memory handle/,
);
for (const descriptor of [
  { handle: 0, elementType: "i32", buffer: new SharedArrayBuffer(4) },
  { handle: -1, elementType: "i32", buffer: new SharedArrayBuffer(4) },
  { handle: 1.5, elementType: "i32", buffer: new SharedArrayBuffer(4) },
  { handle: 0x1_0000_0000, elementType: "i32", buffer: new SharedArrayBuffer(4) },
]) {
  assert.throws(() => synced.sync([descriptor]), /invalid shared memory handle/);
}
assert.throws(
  () => synced.sync([
    { handle: 3, elementType: "I32", buffer: new SharedArrayBuffer(4) },
  ]),
  /unsupported shared memory element type/,
);
assert.throws(
  () => synced.sync([
    { handle: 3, elementType: "i32", buffer: new SharedArrayBuffer(2) },
  ]),
  /buffer size is invalid/,
);
assert.equal(synced.perform({ kind: "sharedMemorySize", handle: 2 }, true).value, 1);
synced.clear();
assert.equal(synced.size, 0);
assert.deepEqual(synced.descriptors(), []);

const entryLimited = new SharedMemoryStore(16, 1);
assert.equal(
  entryLimited.perform(
    { kind: "sharedMemoryAllocate", size: 0, elementType: "i32" },
    true,
  ).type,
  "integer",
);
assert.equal(
  entryLimited.perform(
    { kind: "sharedMemoryAllocate", size: 0, elementType: "i32" },
    true,
  ).type,
  "error",
);
assert.throws(
  () => entryLimited.sync([
    { handle: 1, elementType: "i32", buffer: new SharedArrayBuffer(0) },
    { handle: 2, elementType: "i32", buffer: new SharedArrayBuffer(0) },
  ]),
  /entry count exceeds 1/,
);

console.log("shared memory ok");
