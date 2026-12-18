import assert from "node:assert/strict";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

const outfile = "build/runtime/update-check-test.mjs";
await build({
  entryPoints: ["web/runtime/update-check.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});
const { MAX_UPDATE_RESPONSE_BYTES, readUpdateResponse, updateCheck } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);

const host = (overrides = {}) => ({
  online: true,
  fetchText: async () => "2.0\nhttps://example.test/download\n",
  confirm: () => true,
  open: () => true,
  ...overrides,
});

assert.equal(await updateCheck("https://example.test/version", "2.0", host()), 0);
assert.equal(
  await updateCheck("https://example.test/version", "1.0", host({ confirm: () => false })),
  1,
);
assert.equal(await updateCheck("https://example.test/version", "1.0", host()), 2);
assert.equal(await updateCheck("", "1.0", host()), 3);
assert.equal(
  await updateCheck(
    "https://example.test/version",
    "1.0",
    host({ fetchText: async () => "2.0\n" }),
  ),
  3,
);
assert.equal(
  await updateCheck("https://example.test/version", "1.0", host({ open: () => false })),
  3,
);
assert.equal(
  await updateCheck("https://example.test/version", "1.0", host({ online: false })),
  5,
);
assert.equal(
  await updateCheck(
    "https://example.test/version",
    "1.0",
    host({ fetchText: async () => "x".repeat(MAX_UPDATE_RESPONSE_BYTES + 1) }),
  ),
  3,
);
let releaseFetch;
let receivedSignal;
let confirms = 0;
let opens = 0;
const abort = new AbortController();
const abortedCheck = updateCheck(
  "https://example.test/version",
  "1.0",
  host({
    fetchText: (_url, signal) => {
      receivedSignal = signal;
      return new Promise((resolve) => { releaseFetch = resolve; });
    },
    confirm() { confirms += 1; return true; },
    open() { opens += 1; return true; },
  }),
  abort.signal,
);
abort.abort();
releaseFetch("2.0\nhttps://example.test/download\n");
await assert.rejects(abortedCheck, { name: "AbortError" });
assert.equal(receivedSignal, abort.signal);
assert.equal(confirms, 0);
assert.equal(opens, 0);
let cancelled = false;
const oversized = new Response(new ReadableStream({
  pull(controller) {
    controller.enqueue(new Uint8Array(MAX_UPDATE_RESPONSE_BYTES));
    controller.enqueue(Uint8Array.of(1));
  },
  cancel() {
    cancelled = true;
  },
}));
await assert.rejects(readUpdateResponse(oversized), /size limit/);
assert.equal(cancelled, true);

const browserGlobals = ["navigator", "fetch", "confirm", "document", "open"];
const descriptors = browserGlobals.map((name) => Object.getOwnPropertyDescriptor(globalThis, name));
const link = { href: "", target: "", rel: "", click() { this.clicked = true; } };
try {
  const values = {
    navigator: { onLine: true },
    fetch: async () => new Response("2.0\nhttps://example.test/download\n"),
    confirm: () => true,
    document: { createElement(tag) { assert.equal(tag, "a"); return link; } },
    open: () => { throw new Error("noopener return values do not indicate popup success"); },
  };
  for (const name of browserGlobals) {
    Object.defineProperty(globalThis, name, { configurable: true, value: values[name] });
  }
  assert.equal(await updateCheck("https://example.test/version", "1.0"), 2);
  assert.equal(link.clicked, true);
  assert.equal(link.href, "https://example.test/download");
  assert.equal(link.target, "_blank");
  assert.equal(link.rel, "noopener noreferrer");
} finally {
  browserGlobals.forEach((name, index) => {
    if (descriptors[index]) Object.defineProperty(globalThis, name, descriptors[index]);
    else delete globalThis[name];
  });
}

console.log("update check browser ok");
