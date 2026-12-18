import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/runtime-helpers-test.mjs";
await build({
  stdin: {
    contents: 'export { abortableHostWait, linkAbortSignals, localClockMilliseconds } from "./web/runtime/runtime-helpers.ts"; export { inputValue } from "./web/runtime/runtime-input.ts";',
    resolveDir: process.cwd(),
    sourcefile: "runtime-helpers-test-entry.ts",
  },
  outfile: bundle,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node20",
});

const { abortableHostWait, linkAbortSignals, localClockMilliseconds, inputValue } = await import(`${pathToFileURL(bundle).href}?test=${Date.now()}`);
for (const value of ["42", " \t+42\v\f\r\n"]) {
  assert.deepEqual(inputValue("integer", value), { type: "int", value: 42n });
}
for (const space of ["\u0085", "\u00a0", "\u2003", "\u2028", "\u3000", "\ufeff"]) {
  for (const value of [`${space}1`, `1${space}`]) {
    assert.deepEqual(inputValue("integer", value), { type: "string", value });
  }
}
assert.deepEqual(inputValue("string", " 42 "), { type: "string", value: " 42 " });
for (const offset of [0, -540, 300, 240]) {
  const instant = Date.UTC(2024, 6, 1, 12, 34, 56, 789);
  assert.equal(localClockMilliseconds({ getTime: () => instant, getTimezoneOffset: () => offset }),
    BigInt(instant) + 62_135_596_800_000n - BigInt(offset) * 60_000n);
}
const optional = Promise.resolve(1);
assert.strictEqual(abortableHostWait(optional), optional);

const unhandled = [];
const onUnhandled = (reason) => unhandled.push(reason);
process.on("unhandledRejection", onUnhandled);
try {
  const preAborted = new AbortController();
  const preReason = new Error("pre-aborted");
  let rejectPre;
  const preOperation = new Promise((_, reject) => { rejectPre = reject; });
  preAborted.abort(preReason);
  await assert.rejects(
    abortableHostWait(preOperation, preAborted.signal),
    (error) => error === preReason,
  );
  rejectPre(new Error("late pre-abort failure"));

  const inFlight = new AbortController();
  const inFlightReason = new Error("in-flight abort");
  let resolveInFlight;
  const inFlightOperation = new Promise((resolve) => { resolveInFlight = resolve; });
  const inFlightWait = abortableHostWait(inFlightOperation, inFlight.signal);
  inFlight.abort(inFlightReason);
  await assert.rejects(
    inFlightWait,
    (error) => error === inFlightReason,
  );
  resolveInFlight("late success");

  const lateReject = new AbortController();
  const lateReason = new Error("late rejection abort");
  let rejectLate;
  const lateOperation = new Promise((_, reject) => { rejectLate = reject; });
  const lateWait = abortableHostWait(lateOperation, lateReject.signal);
  lateReject.abort(lateReason);
  await assert.rejects(lateWait, (error) => error === lateReason);
  rejectLate(new Error("observed late rejection"));
  await new Promise((resolve) => setTimeout(resolve, 25));
  assert.deepEqual(unhandled, []);

  const lateBitmap = new AbortController();
  let resolveBitmap;
  let closedBitmap = 0;
  const bitmapOperation = new Promise((resolve) => { resolveBitmap = resolve; });
  const bitmapWait = abortableHostWait(
    bitmapOperation,
    lateBitmap.signal,
    (bitmap) => { bitmap.close(); },
  );
  lateBitmap.abort(new Error("late bitmap abort"));
  await assert.rejects(bitmapWait, /late bitmap abort/);
  resolveBitmap({ close: () => { closedBitmap += 1; } });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(closedBitmap, 1);
} finally {
  process.off("unhandledRejection", onUnhandled);
}

const owner = new AbortController();
const caller = new AbortController();
const linked = linkAbortSignals(owner.signal, caller.signal);
const linkedReason = new Error("linked abort");
caller.abort(linkedReason);
assert.equal(linked.signal.reason, linkedReason);
linked.cleanup();
const cleanedOwner = new AbortController();
const cleanedCaller = new AbortController();
const cleaned = linkAbortSignals(cleanedOwner.signal, cleanedCaller.signal);
cleaned.cleanup();
cleanedCaller.abort(new Error("ignored abort"));
assert.equal(cleaned.signal.aborted, false);

console.log("runtime helpers ok");
