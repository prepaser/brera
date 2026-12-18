import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/output-log-test.mjs";
await build({
  entryPoints: ["web/runtime/output-log.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});

const { outputLogBytes } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);
const decoder = new TextDecoder();
const hidden = outputLogBytes("line\r\n", true);
assert.deepEqual([...hidden.slice(0, 3)], [0xef, 0xbb, 0xbf]);
assert.equal(decoder.decode(hidden.slice(3)), "line\r\n");

const visible = decoder.decode(
  outputLogBytes("line\r\n", false, {
    title: "Example",
    version: "1.234",
    patchVersions: ["patch-a", "patch-b"],
  }).slice(3),
);
assert.match(visible, /^Environment information\r\nBrera\r\n/);
assert.match(visible, /Variant\r\nExample 1\.234\r\n/);
assert.match(visible, /Patch version\r\npatch-a\+patch-b\r\n/);
assert.match(visible, /\r\nLog\r\nline\r\n$/);

console.log("output log ok");
