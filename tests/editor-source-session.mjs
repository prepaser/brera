import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
await build({
  stdin: {
    contents: 'export { EditorSourceSession } from "./web/runtime/editor-source-session.ts";',
    resolveDir: process.cwd(),
    sourcefile: "editor-source-session-test.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: "build/runtime/editor-source-session-test.mjs",
});

const { EditorSourceSession } = await import(
  `../build/runtime/editor-source-session-test.mjs?${Date.now()}`,
);

function deferredReader() {
  const pending = [];
  let closeCount = 0;
  return {
    length: 1,
    metadata: [{ path: "ERB/TEST.ERB", layer: 0 }],
    read() {
      return new Promise((resolve, reject) => pending.push({ resolve, reject }));
    },
    async close() {
      closeCount += 1;
    },
    pending,
    closeCount: () => closeCount,
  };
}

const first = deferredReader();
const second = deferredReader();
const session = new EditorSourceSession();
session.replace(first);
const firstToken = session.beginRead();
const firstRead = session.read(firstToken, 0);
session.replace(second);
assert.equal(first.closeCount(), 1);
assert.equal(session.isCurrent(firstToken), false);
first.pending[0].resolve({ path: "ERB/OLD.ERB", layer: 0, text: "old" });
await assert.rejects(firstRead, { name: "AbortError" });

const secondToken = session.beginRead();
const secondRead = session.read(secondToken, 0);
assert.equal(session.isCurrent(secondToken), true);
second.pending[0].resolve({ path: "ERB/NEW.ERB", layer: 0, text: "new" });
assert.deepEqual(await secondRead, {
  path: "ERB/NEW.ERB",
  layer: 0,
  text: "new",
});

const overwritten = session.beginRead();
const overwrittenRead = session.read(overwritten, 0);
const latest = session.beginRead();
const latestRead = session.read(latest, 0);
assert.equal(session.isCurrent(overwritten), false);
second.pending[2].resolve({ path: "ERB/LATEST.ERB", layer: 0, text: "latest" });
await assert.rejects(overwrittenRead, { name: "AbortError" });
assert.deepEqual(await latestRead, {
  path: "ERB/LATEST.ERB",
  layer: 0,
  text: "latest",
});

const rejectedReader = deferredReader();
session.replace(rejectedReader);
const rejectedToken = session.beginRead();
const rejectedRead = session.read(rejectedToken, 0);
session.replace(null);
assert.equal(rejectedReader.closeCount(), 1);
rejectedReader.pending[0].reject(new Error("late source failure"));
await assert.rejects(rejectedRead, { name: "AbortError" });
assert.equal(session.isCurrent(rejectedToken), false);

assert.equal(second.closeCount(), 1);
const third = deferredReader();
session.replace(third);
session.replace(third);
session.replace(null);
session.replace(null);
assert.equal(third.closeCount(), 1);

console.log("editor source session ok");
