import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { encode as referenceEncode } from "@msgpack/msgpack";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/protocol-test.mjs";
await build({
  entryPoints: ["web/runtime/protocol.ts"],
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
});

const {
  PROTOCOL_VERSION,
  assertRequest,
  assertResponse,
  assertWorkerMessage,
  assertWorkerReady,
  decodePacket,
  encodePacket,
  encodePacketChunks,
  encodeRuntimePacket,
} = await import(`${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`);

const isolatedSurrogate = `A${String.fromCharCode(0xd83d)}B`;
const binarySource = Uint8Array.of(1, 2, 3);
const arrayBufferSource = Uint8Array.of(4, 5, 6).buffer;
const typedSource = new Uint16Array([1, 2]);
const viewSource = new DataView(Uint8Array.of(3, 4).buffer);
const dateSource = new Date("2026-01-02T03:04:05.000Z");
for (const value of [
  null,
  true,
  -1,
  1n << 62n,
  "한글😀",
  binarySource,
  typedSource,
  viewSource,
  dateSource,
  { nested: ["x", 42], empty: {} },
]) {
  const packet = encodePacket(value);
  const expected = referenceEncode(value, { useBigInt64: true });
  assert.deepEqual(packet, expected);
  assert.equal(packet.byteOffset, 0);
  assert.equal(packet.buffer.byteLength, packet.byteLength);
  encodePacket({ later: "x".repeat(8192) });
  assert.deepEqual(packet, expected, "a later encoder must not overwrite an earlier packet");
  structuredClone(packet, { transfer: [packet.buffer] });
  assert.equal(packet.byteLength, 0);
}
assert.deepEqual(binarySource, Uint8Array.of(1, 2, 3));
assert.deepEqual(
  encodePacket(arrayBufferSource),
  referenceEncode(Uint8Array.of(4, 5, 6), { useBigInt64: true }),
);
const shared = { value: 1n };
const sharedValue = { left: shared, right: shared };
assert.deepEqual(
  encodePacket(sharedValue),
  referenceEncode({ left: { value: 1n }, right: { value: 1n } }, { useBigInt64: true }),
);
assert.deepEqual(decodePacket(encodePacket(sharedValue)), {
  left: { value: 1n },
  right: { value: 1n },
});
assert.throws(
  () => encodePacket(new Map([["value", 1]])),
  /Map values are not supported in MessagePack packets/,
);
assert.deepEqual(encodePacket(isolatedSurrogate), Uint8Array.of(0xc7, 6, 42, 65, 0, 0x3d, 0xd8, 66, 0));
assert.equal(decodePacket(encodePacket(isolatedSurrogate)), isolatedSurrogate);
assert.deepEqual(
  decodePacket(encodePacket({ nested: [isolatedSurrogate, "A😀B"] })),
  { nested: [isolatedSurrogate, "A😀B"] },
);

function concatChunks(chunks) {
  const size = chunks.reduce((total, chunk) => total + chunk.byteLength, 0);
  const output = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}

async function collectChunks(iterator) {
  const chunks = [];
  for await (const chunk of iterator) chunks.push(chunk.slice());
  return chunks;
}

const chunkValues = [
  "한".repeat(90_000) + "😀",
  "a".repeat(1_048_575) + "😀끝",
  "x".repeat(1_048_577),
  `A${String.fromCharCode(0xd83d)}B${String.fromCharCode(0xdc00)}C`,
  { [`key${String.fromCharCode(0xd800)}`]: "value", nested: [1n << 62n, -0.5, true] },
  Uint8Array.from({ length: 1_048_579 }, (_, index) => index & 0xff),
  new ArrayBuffer(8),
  typedSource,
  viewSource,
  dateSource,
];
for (const value of chunkValues) {
  const chunks = await collectChunks(encodePacketChunks(value));
  assert.ok(chunks.length > 0);
  assert.ok(chunks.every((chunk) => chunk.byteLength <= 1_048_576));
  assert.deepEqual(concatChunks(chunks), encodePacket(value));
}
for (const value of [
  "x".repeat(1_048_577),
  { key: "value", nested: [1n << 62n, -0.5, true] },
  Uint8Array.from({ length: 1_048_579 }, (_, index) => index & 0xff),
]) {
  assert.deepEqual(
    concatChunks(await collectChunks(encodePacketChunks(value))),
    referenceEncode(value, { useBigInt64: true }),
  );
}
const mutableBinary = Uint8Array.of(1, 2, 3);
const mutableChunks = encodePacketChunks(mutableBinary);
mutableBinary[0] = 9;
assert.deepEqual(concatChunks(await collectChunks(mutableChunks)), encodePacket(Uint8Array.of(1, 2, 3)));
const mutableDate = new Date("2026-01-02T03:04:05.000Z");
const dateChunks = encodePacketChunks(mutableDate);
mutableDate.setTime(Date.parse("2030-01-01T00:00:00.000Z"));
assert.deepEqual(
  concatChunks(await collectChunks(dateChunks)),
  encodePacket(new Date("2026-01-02T03:04:05.000Z")),
);
const reusable = encodePacketChunks("a".repeat(3 * 1_048_576));
await reusable.next();
const reusableFirst = (await reusable.next()).value;
const reusableSecond = (await reusable.next()).value;
assert.equal(reusableFirst.buffer, reusableSecond.buffer);
const interleavedA = encodePacketChunks("a".repeat(1_048_577));
const interleavedB = encodePacketChunks("b".repeat(1_048_577));
await interleavedA.next();
const interleavedAChunk = (await interleavedA.next()).value;
await interleavedB.next();
const interleavedBChunk = (await interleavedB.next()).value;
assert.notEqual(interleavedAChunk.buffer, interleavedBChunk.buffer);
assert.equal(interleavedAChunk[0], "a".charCodeAt(0));
const stringBuffers = new Set();
for await (const chunk of encodePacketChunks(Array.from({ length: 16 }, (_, index) =>
  (index % 2 ? String.fromCharCode(0xd800) : "a").repeat(70_000)))) {
  if (chunk.byteLength > 65_536) stringBuffers.add(chunk.buffer);
}
assert.equal(stringBuffers.size, 1, "long UTF-8 and UTF-16 strings must reuse one scratch buffer");

for (const length of [31, 32, 255, 256, 65_535, 65_536, 65_537]) {
  const value = "x".repeat(length);
  assert.deepEqual(concatChunks(await collectChunks(encodePacketChunks(value))), encodePacket(value));
}
for (const length of [15, 16, 65_535, 65_536]) {
  const array = Array.from({ length }, () => null);
  assert.deepEqual(concatChunks(await collectChunks(encodePacketChunks(array))), encodePacket(array));
  const map = Object.fromEntries(Array.from({ length }, (_, index) => [`k${index}`, null]));
  assert.deepEqual(concatChunks(await collectChunks(encodePacketChunks(map))), encodePacket(map));
}
for (const length of [1, 2, 4, 8, 64, 128, 32_768]) {
  const value = `${"x".repeat(Math.max(0, length - 1))}${String.fromCharCode(0xd800)}`;
  const packet = concatChunks(await collectChunks(encodePacketChunks(value)));
  assert.deepEqual(packet, encodePacket(value));
  const expectedHeader = length <= 8
    ? { 1: [0xd5, 42], 2: [0xd6, 42], 4: [0xd7, 42], 8: [0xd8, 42] }[length]
    : length === 64
      ? [0xc7, 128, 42]
      : length === 128
        ? [0xc8, 1, 0, 42]
        : [0xc9, 0, 1, 0, 0, 42];
  assert.deepEqual([...packet.slice(0, expectedHeader.length)], expectedHeader);
}
for (const length of [50, 51, 65_537]) {
  const key = `${"k".repeat(length - 1)}${String.fromCharCode(0xd800)}`;
  const value = { [key]: { nested: "ok" } };
  assert.deepEqual(concatChunks(await collectChunks(encodePacketChunks(value))), encodePacket(value));
}
const nested = (depth) => {
  let value = null;
  for (let index = 0; index < depth; index += 1) value = [value];
  return value;
};
await collectChunks(encodePacketChunks(nested(99)));
assert.throws(() => encodePacketChunks(nested(100)), /Too deep objects/);

for (const value of chunkValues) {
  assert.deepEqual(concatChunks(await collectChunks(encodePacketChunks(value, undefined, { snapshot: false }))), encodePacket(value));
}
for (const text of ["a".repeat(16 * 1_048_576), "😀".repeat(8 * 1_048_576)]) {
  const controller = new AbortController();
  const reason = new Error("packet encoding canceled");
  const pending = collectChunks(encodePacketChunks({ text }, controller.signal));
  const timer = setTimeout(() => controller.abort(reason), 0);
  try {
    await assert.rejects(pending, error => error === reason);
  } finally {
    clearTimeout(timer);
  }
}

assert.equal(assertRequest({ type: "inspect" }).type, "inspect");
assert.deepEqual(assertRequest({ type: "inspect", targets: ["CELL:1"] }).targets, ["CELL:1"]);
assert.throws(() => assertRequest({ type: "inspect", targets: [1] }), /invalid Brera inspect request/);
{
  const request = { type: "decodeSaveDocument", data: Uint8Array.of(1), expectedFileType: 0 };
  assert.deepEqual(assertRequest(decodePacket(encodePacket(request))), request);
}
for (const type of ["taskStart", "taskStartOwned"]) {
  const request = { type, function: "WORK", arguments: [{ type: "int", value: 7n }] };
  assert.deepEqual(assertRequest(decodePacket(encodePacket(request))), request);
  assert.throws(() => assertRequest({ ...request, arguments: [null] }), /invalid Brera/);
}

assert.equal(
  assertRequest({
    type: "prepareProject",
    bundle: { profile: "emuEe", sources: [] },
    dataFiles: [{ path: "_Replace.csv", text: "起動時簡略表示,Loading..." }],
  }).type,
  "prepareProject",
);
const consoleDisplay = {
  windowX: 760,
  windowY: 480,
  fontSize: 18,
  lineHeight: 19,
  sizableWindow: true,
  fontName: "ＭＳ ゴシック",
  drawLineString: "-",
  buttonWrap: false,
  legacyLinefeed: false,
  maxLog: 5000,
  useMouse: true,
  useKeyMacro: true,
  foregroundColor: 0xc0c0c0,
  backgroundColor: 0,
};
assert.equal(
  assertResponse({ type: "projectPrepared", loadLabel: "Loading...", consoleDisplay }).type,
  "projectPrepared",
);
assert.equal(
  assertRequest({
    type: "debugConfigure",
    breakpoints: [{ id: 1, source: 0, line: 2, condition: "VALUE > 0", enabled: true }],
  }).type,
  "debugConfigure",
);
assert.equal(assertRequest({ type: "debugCommand", command: "stepOver" }).type, "debugCommand");
assert.throws(
  () => assertRequest({ type: "debugCommand", command: "skip" }),
  /invalid Brera debugCommand request/,
);
assert.equal(
  assertRequest({
    type: "load",
    bundle: {
      profile: "emuEe",
      sources: [{ path: "ERB/TITLE.ERB", text: "@SYSTEM_TITLE", layer: 0 }],
    },
    dataFiles: [{ path: "CSV/GAMEBASE.CSV", text: "コード,1", layer: 100 }],
  }).type,
  "load",
);
assert.throws(
  () => assertRequest({
    type: "load",
    bundle: { profile: "emuEe", sources: [] },
    dataFiles: [{ path: "CSV/GAMEBASE.CSV", text: "コード,1", layer: 1.5 }],
  }),
  /invalid Brera load request/,
);
assert.equal(
  assertRequest({
    type: "load",
    bundle: {
      profile: "emuEe",
      sources: [],
      characterTemplates: [{ no: -(1n << 63n), csvNo: (1n << 63n) - 1n, values: [] }],
    },
    dataFiles: [],
  }).type,
  "load",
);
assert.throws(
  () =>
    assertRequest({
      type: "load",
      bundle: {
        profile: "emuEe",
        sources: [],
        characterTemplates: [{ csvNo: 0, values: [] }],
      },
      dataFiles: [],
    }),
  /invalid Brera load request/,
);
assert.equal(
  assertRequest({
    type: "loadStreamed",
    bundle: { profile: "emuEe", sources: [] },
    sources: [{ path: "ERB/TITLE.ERB", layer: 0, bytes: 13 }],
    dataFiles: [],
  }).type,
  "loadStreamed",
);
assert.throws(
  () =>
    assertRequest({
      type: "loadStreamed",
      bundle: { profile: "emuEe", sources: [] },
      sources: [{ path: "ERB/TITLE.ERB", layer: 0, bytes: -1 }],
      dataFiles: [],
    }),
  /invalid Brera loadStreamed request/,
);
for (const type of ["loadArtifact", "reloadArtifact"]) {
  for (const size of [255, 256, 65535, 65536]) {
    const artifact = new Uint8Array(size + 2).subarray(1, -1).fill(42);
    const request = { type, cacheIdentity: "core:source", artifact };
    assert.equal(assertRequest(request).type, type);
    const packet = encodeRuntimePacket(request);
    assert.deepEqual(packet, encodePacket({ protocol: PROTOCOL_VERSION, request }));
    structuredClone(packet, { transfer: [packet.buffer] });
    assert.equal(artifact.byteLength, size);
  }
}
assert.throws(
  () =>
    assertRequest({
      type: "loadArtifact",
      artifact: new Uint8Array(),
    }),
  /invalid Brera loadArtifact request/,
);

assert.equal(
  assertWorkerMessage({
    id: 1,
    packet: new ArrayBuffer(0),
    compileSources: ["@SYSTEM_TITLE"],
  }).compileSources?.length,
  1,
);
assert.throws(
  () =>
    assertWorkerMessage({
      id: 1,
      packet: new ArrayBuffer(0),
      compileSources: [1],
    }),
  /invalid Brera worker message/,
);
assert.throws(
  () =>
    assertRequest({
      type: "load",
      bundle: { profile: "emuEe", sources: [{ path: "bad", text: "", layer: 1.5 }] },
      dataFiles: [],
    }),
  /invalid Brera load request/,
);
assert.throws(
  () => assertRequest({ type: "run", budget: -1 }),
  /invalid Brera run request/,
);
assert.throws(
  () =>
    assertRequest({
      type: "hostResponse",
      id: 1n,
      response: { type: "paths", paths: [1], found: true },
    }),
  /invalid Brera hostResponse request/,
);
assert.throws(
  () => assertRequest({ type: "codecDecode", format: "json", data: new Uint8Array() }),
  /invalid Brera codecDecode request/,
);
assert.throws(
  () =>
    assertRequest({
      type: "codecEncode",
      document: {
        format: "esav",
        document: {
          fileType: 0,
          code: 1n,
          version: 1n,
          description: "bad",
          characters: [],
          variables: [{ key: "VALUE", value: { type: "int", value: 1.5 } }],
        },
      },
      compressed: false,
    }),
  /invalid Brera codecEncode request/,
);
const emptyEsav = {
  fileType: 0,
  code: 0n,
  version: 0n,
  description: "",
  characters: [],
  variables: [],
};
for (const document of [
  { ...emptyEsav, code: 1n << 63n },
  { ...emptyEsav, version: -(1n << 63n) - 1n },
  {
    ...emptyEsav,
    variables: [{ key: "VALUE", value: { type: "int", value: 1n << 64n } }],
  },
  {
    ...emptyEsav,
    variables: [{
      key: "VALUE",
      value: { type: "intArray", value: { dimensions: [0x1_0000_0000], values: [] } },
    }],
  },
  {
    ...emptyEsav,
    variables: [{
      key: "VALUE",
      value: {
        type: "sparseIntArrayRange",
        value: {
          dimensions: [4],
          default: 0,
          defaultRanges: [{ dimensions: [0], value: 1 }],
          values: [],
        },
      },
    }],
  },
]) {
  assert.throws(
    () => assertRequest({
      type: "codecEncode",
      document: { format: "esav", document },
      compressed: false,
    }),
    /invalid Brera codecEncode request/,
  );
}
const maxRsav = {
  format: "rsav",
  document: {
    code: 0xffff_ffff,
    version: 0xffff_ffff,
    description: "",
    body: { signed: -(1n << 63n), unsigned: (1n << 64n) - 1n },
  },
};
assert.equal(
  assertRequest({ type: "codecEncode", document: maxRsav, compressed: false }).type,
  "codecEncode",
);
const rsavSpecialValues = {
  format: "rsav",
  document: {
    code: 1,
    version: 1,
    description: "special values",
    body: { typed: typedSource, view: viewSource, date: dateSource },
  },
};
assert.equal(
  assertRequest({ type: "codecEncode", document: rsavSpecialValues, compressed: false }).type,
  "codecEncode",
);
const cyclicRsav = {};
cyclicRsav.self = cyclicRsav;
assert.throws(
  () => assertRequest({
    type: "codecEncode",
    document: {
      format: "rsav",
      document: { code: 1, version: 1, description: "cycle", body: cyclicRsav },
    },
    compressed: false,
  }),
  /invalid Brera codecEncode request/,
);
for (const body of [
  { value: new Date(Number.NaN) },
  JSON.parse('{"variables":{"__proto__":123}}'),
  { variables: { [String.fromCharCode(0xd800)]: 123 } },
]) {
  assert.throws(
    () => assertRequest({
      type: "codecEncode",
      document: { format: "rsav", document: { code: 1, version: 1, description: "invalid", body } },
      compressed: false,
    }),
    /invalid Brera codecEncode request/,
  );
}
assert.throws(
  () => assertRequest({
    type: "codecEncode",
    document: {
      format: "rsav",
      document: {
        code: 0,
        version: 0,
        description: "",
        body: { fields: new Map([["value", 1]]) },
      },
    },
    compressed: false,
  }),
  /invalid Brera codecEncode request/,
);
assert.equal(
  assertResponse({ type: "codecDocument", document: maxRsav }).type,
  "codecDocument",
);
assert.throws(
  () => assertRequest({
    type: "codecEncode",
    document: {
      format: "rsav",
      document: { code: 0, version: 0, description: "", body: { value: 1n << 64n } },
    },
    compressed: false,
  }),
  /invalid Brera codecEncode request/,
);

const valid = {
  type: "event",
  event: {
    type: "outputBatch",
    ops: [
      { op: "color", rgb: null },
      { op: "surfaceBackground", rgb: 0x010203 },
      { op: "plainText", text: "[1] literal" },
      { op: "button", label: "choice", value: { type: "int", value: 7n } },
      {
        op: "image",
        source: "face",
        buttonSource: null,
        mappingSource: null,
        height: 100,
        heightPx: false,
        width: 0,
        widthPx: false,
        y: 0,
        yPx: false,
        alt: "<img src='face'>",
        value: null,
      },
      { op: "space", width: 50, widthPx: false },
      { op: "noBreak", enabled: true },
      { op: "position", x: 12 },
      {
        op: "rectangle",
        x: 0,
        xPx: false,
        y: 0,
        yPx: false,
        width: 100,
        widthPx: false,
        height: 100,
        heightPx: false,
        color: 0xffffff,
        buttonColor: 0x00ff00,
        alt: "<shape type='rect' param='100'>",
        value: null,
      },
      {
        op: "division",
        x: -10,
        xPx: true,
        y: 0,
        yPx: false,
        width: 200,
        widthPx: false,
        height: 80,
        heightPx: true,
        depth: -1,
        color: 0x503030,
        relative: true,
        margin: [],
        marginPx: [],
        padding: [1, 2, 1, 2],
        paddingPx: [true, true, true, true],
        border: [],
        borderPx: [],
        radius: [],
        radiusPx: [],
        borderColors: [],
        head: "<div xpos='-10px' ypos='0' width='200' height='80px'>",
        ops: [{ op: "text", text: "child" }],
      },
      {
        op: "htmlIsland",
        ops: [{ op: "text", text: "overlay" }],
      },
      { op: "htmlIslandClear" },
      { op: "debugText", text: "trace" },
      { op: "debugNewline" },
      { op: "debugClear" },
      {
        op: "tooltip",
        content: "details",
        image: false,
        custom: false,
        foreground: 0xffffff,
        background: 0,
        delay: 500,
        duration: 5000,
        font: "",
        fontSize: 0,
        format: 0,
      },
    ],
  },
};

assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "debugPause",
      reason: "breakpoint",
      breakpointId: 1,
      function: "SYSTEM_TITLE",
      span: { source: 0, line: 2, column: 1, length: 5 },
      depth: 1,
      fault: null,
    },
  }).type,
  "event",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "needInput",
      kind: "enterKey",
      one: false,
      generation: 3n,
      timeoutMs: null,
      displayTimeRemain: false,
      timeoutMessage: null,
      animationIntervalMs: null,
      canClick: true,
      acceptButtons: false,
      acceptInput: true,
      stopMesskip: true,
    },
  }).type,
  "event",
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "needInput",
        kind: "enterKey",
        one: false,
        generation: 3n,
        timeoutMs: null,
        displayTimeRemain: false,
        timeoutMessage: null,
        animationIntervalMs: null,
        canClick: true,
        acceptButtons: false,
        acceptInput: true,
        stopMesskip: null,
      },
    }),
  /invalid Brera event response/,
);
assert.deepEqual(assertResponse(decodePacket(encodePacket(valid))), valid);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "needInput",
      kind: "integer",
      one: false,
      generation: (1n << 64n) - 1n,
      inputSite: "script:123",
      timeoutMs: 0xffff_ffff,
      displayTimeRemain: false,
      timeoutMessage: null,
      animationIntervalMs: null,
      canClick: false,
      acceptButtons: true,
      acceptInput: true,
    },
  }).type,
  "event",
);
for (const event of [
  {
    type: "needInput",
    kind: "integer",
    one: false,
    generation: 1n,
    inputSite: 123,
    timeoutMs: null,
    displayTimeRemain: false,
    timeoutMessage: null,
    animationIntervalMs: null,
    canClick: false,
    acceptButtons: true,
    acceptInput: true,
  },
  {
    type: "needInput",
    kind: "integer",
    one: false,
    generation: -1,
    timeoutMs: null,
    displayTimeRemain: false,
    timeoutMessage: null,
    animationIntervalMs: null,
    canClick: false,
    acceptButtons: true,
    acceptInput: true,
  },
  {
    type: "needInput",
    kind: "integer",
    one: false,
    generation: 1n << 64n,
    timeoutMs: -1,
    displayTimeRemain: false,
    timeoutMessage: null,
    animationIntervalMs: 0x1_0000_0000,
    canClick: false,
    acceptButtons: true,
    acceptInput: true,
  },
  {
    type: "needInput",
    kind: "integer",
    one: false,
    generation: 1n,
    timeoutMs: 1n,
    displayTimeRemain: false,
    timeoutMessage: null,
    animationIntervalMs: null,
    canClick: false,
    acceptButtons: true,
    acceptInput: true,
  },
]) {
  assert.throws(
    () => assertResponse({ type: "event", event }),
    /invalid Brera event response/,
  );
}
for (const op of [
  { ...valid.event.ops[4], mappingSource: 7 },
  { ...valid.event.ops[5], width: 0x8000_0000 },
  { ...valid.event.ops[0], rgb: -1 },
  { ...valid.event.ops[1], rgb: -1 },
  { ...valid.event.ops[7], x: 0x8000_0000 },
]) {
  assert.throws(
    () => assertResponse({ type: "event", event: { type: "outputBatch", ops: [op] } }),
    /invalid Brera event response/,
  );
}
assert.deepEqual(
  assertResponse({ type: "evaluation", value: { type: "string", value: "ok" } }),
  { type: "evaluation", value: { type: "string", value: "ok" } },
);
assert.equal(
  assertResponse({
    type: "evaluationFailed",
    fault: {
      code: "E_REPL_SYNTAX",
      message: "invalid expression",
      span: { source: 0, line: 1, column: 1, length: 1 },
      function: null,
      frames: [],
      variable: null,
      indices: [],
    },
  }).type,
  "evaluationFailed",
);
assert.throws(
  () => assertResponse({ type: "evaluation", value: { type: "int", value: 1.5 } }),
  /invalid Brera evaluation response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "evaluationFailed",
      fault: {
        code: "E_REPL_SYNTAX",
        message: "invalid expression",
        span: { source: 0, line: -1, column: 1, length: 1 },
        function: null,
        frames: [],
        variable: null,
        indices: [],
      },
    }),
  /invalid Brera evaluationFailed response/,
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "needInput",
      kind: "anyValue",
      one: false,
      generation: 1n,
      timeoutMs: null,
      displayTimeRemain: false,
      timeoutMessage: null,
      animationIntervalMs: null,
      canClick: false,
      acceptButtons: true,
      acceptInput: true,
    },
  }).type,
  "event",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "needInput",
      kind: "primitiveMouseKey",
      one: false,
      generation: 2n,
      timeoutMs: 5000,
      displayTimeRemain: false,
      timeoutMessage: null,
      animationIntervalMs: null,
      canClick: false,
      acceptButtons: false,
      acceptInput: false,
    },
  }).type,
  "event",
);
for (const request of [
  { kind: "spriteCreated", name: "face" },
  { kind: "spriteState", name: "face", property: "width" },
  { kind: "htmlDisplayLine", index: 0n },
  { kind: "htmlPopPrinting" },
  { kind: "htmlLayout", html: "<b>AB</b>", operation: "length", argument: 0n, focusColor: 0xffff00 },
  { kind: "keyState", keyCode: 13, triggered: true },
  { kind: "mousePosition", dimension: "x" },
  { kind: "hoveredButton" },
  { kind: "textBox", command: "get", text: null },
  { kind: "textBox", command: "set", text: "draft" },
  { kind: "textBox", command: "clear", text: null },
  { kind: "textBoxPosition", x: 10, y: 5, width: 200 },
  { kind: "textBoxPosition", x: null, y: null, width: null },
  { kind: "updateCheck", url: "https://example.test/version.txt", version: "1.0" },
  { kind: "setBackgroundImage", name: "BG", depth: -1n, opacity: 128n },
  { kind: "removeBackgroundImage", name: "BG" },
  { kind: "clearBackgroundImage" },
  {
    kind: "asyncStart",
    function: "HEAVY_CALC",
    arguments: [{ type: "int", value: 1n }],
  },
  { kind: "asyncStatus", handle: 1 },
  { kind: "asyncWait", handle: 1, timeoutMs: null },
  { kind: "asyncCancel", handle: 1 },
  { kind: "asyncError", handle: 1 },
  { kind: "sharedMemoryAvailable" },
  { kind: "sharedMemoryAllocate", size: 16, elementType: "i32" },
  { kind: "sharedMemorySize", handle: 1 },
  { kind: "sharedMemoryFree", handle: 1 },
  { kind: "sharedMemoryRead", handle: 1, index: 0, raw: false },
  { kind: "sharedMemoryWrite", handle: 1, index: 0, value: 2n, raw: true },
  { kind: "sharedMemoryAdd", handle: 1, index: 0, value: 2n },
  {
    kind: "sharedMemoryCompareExchange",
    handle: 1,
    index: 0,
    expected: 2n,
    value: 3n,
  },
]) {
  assert.equal(
    assertResponse({
      type: "event",
      event: { type: "hostRequest", id: 8n, request },
    }).type,
    "event",
  );
}
for (const command of [
  "createFromFile",
  "load",
  "save",
  "drawGraphics",
  "drawGraphicsMasked",
  "drawSprite",
  "setFont",
  "drawText",
  "getTextSize",
]) {
  assert.equal(
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 9n,
        request: { kind: "graphics", command, arguments: [] },
      },
    }).type,
    "event",
  );
}
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 10n,
        request: { kind: "graphics", command: "unknown", arguments: [] },
      },
    }),
  /invalid Brera event response/,
);
for (const request of [
  { kind: "keyState", keyCode: 256, triggered: false },
  { kind: "keyState", keyCode: 13, triggered: 1 },
  { kind: "mousePosition", dimension: "depth" },
  { kind: "htmlLayout", html: "AB", operation: "unknown", argument: 0n, focusColor: 0xffff00 },
  { kind: "setBackgroundImage", name: "BG", depth: "0", opacity: 255n },
  { kind: "removeBackgroundImage", name: 1 },
]) {
  assert.throws(
    () =>
      assertResponse({
        type: "event",
        event: { type: "hostRequest", id: 11n, request },
      }),
    /invalid Brera event response/,
  );
}
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 6n,
      request: { kind: "fontAvailable", name: "Brera Era Mono" },
    },
  }).type,
  "event",
);
assert.equal(
  assertResponse({
    type: "event",
    event: { type: "hostRequest", id: 8n, request: { kind: "timePoint" } },
  }).type,
  "event",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 3n,
      request: {
        kind: "writeSaveData",
        path: "sav/save00.sav",
        binary: false,
        compressed: false,
        utf8: true,
        document: {
          code: 1n,
          version: 2n,
          description: "sparse slot",
          userCharacterVariables: ["custom", "CUSTOM"],
          characters: [],
          variables: [
            {
              key: "FLAGS",
              value: {
                type: "sparseIntArray",
                value: { dimensions: [10000000], default: 0n, values: [[7, 3n]] },
              },
            },
            {
              key: "NAMES",
              value: {
                type: "sparseStringArray",
                value: { dimensions: [10000000], default: "", values: [[9, "name"]] },
              },
            },
          ],
        },
      },
    },
  }).event.request.document.variables.length,
  2,
);
for (const value of [
  { type: "sparseIntArray", value: { dimensions: [4], default: "0", values: [] } },
  { type: "sparseIntArray", value: { dimensions: [4], default: 0n, values: [[-1, 1n]] } },
  { type: "sparseIntArray", value: { dimensions: [4], default: 0n, values: [[0x1_0000_0000, 1n]] } },
  { type: "sparseIntArray", value: { dimensions: [4], default: 0n, values: [[0, 1n, 2n]] } },
  { type: "sparseStringArray", value: { dimensions: [4], default: "", values: [[0, 1]] } },
]) {
  assert.throws(
    () =>
      assertResponse({
        type: "event",
        event: {
          type: "hostRequest",
          id: 3n,
          request: {
            kind: "writeSaveData",
            path: "sav/save00.sav",
            binary: false,
            utf8: true,
            compressed: false,
            document: {
              code: 1n,
              version: 2n,
              description: "malformed sparse slot",
              characters: [],
              variables: [{ key: "VALUE", value }],
            },
          },
        },
      }),
    /invalid Brera event response/,
  );
}
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 7n,
        request: { kind: "fontAvailable", name: 1 },
      },
    }),
  /invalid Brera event response/,
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 3n,
      request: { kind: "clientSize", dimension: "width" },
    },
  }).type,
  "event",
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 4n,
        request: { kind: "clientSize", dimension: "depth" },
      },
    }),
  /invalid Brera event response/,
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 5n,
      request: { kind: "activeState" },
    },
  }).type,
  "event",
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "outputBatch",
        ops: [{ op: "button", label: "bad", value: { type: "int", value: 1.5 } }],
      },
    }),
  /invalid Brera event response/,
);
assert.throws(
  () => assertResponse({ type: "fault", fault: { code: "E", message: "bad" } }),
  /invalid Brera fault response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "inspection",
      variables: [["X", { type: "wat" }]],
      frames: [],
      sources: [],
      approximations: [],
      execution: { functions: [], builtins: [], specialCapabilities: [] },
    }),
  /invalid Brera inspection response/,
);
assert.equal(
  assertResponse({
    type: "inspection",
    variables: [["X", { type: "int", value: 1n }]],
    mutationTargets: [["VALUE", "VALUE:1,0"]],
    targetValues: [["CELL:1", { type: "int", value: 1n }], ["VALUE:1,0", null]],
    frames: [["SYSTEM_TITLE", { source: 0, line: 2, column: 1, length: 4 }]],
    sources: ["ERB/TITLE.ERB"],
    sourceOrder: [0],
    approximations: [
      {
        builtin: "GETLINESTR",
        reason: "browser cell width",
        span: { source: 0, line: 2, column: 1, length: 11 },
        count: 2n,
      },
    ],
    execution: {
      functions: ["SYSTEM_TITLE"],
      builtins: ["PRINTL"],
      specialCapabilities: [],
    },
  }).type,
  "inspection",
);
assert.throws(
  () => assertResponse({
    type: "inspection", variables: [], mutationTargets: [["VALUE", 1]],
    frames: [], sources: [], sourceOrder: [], approximations: [],
    execution: { functions: [], builtins: [], specialCapabilities: [] },
  }),
  /invalid Brera inspection response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "inspection",
      variables: [],
      frames: [["SYSTEM_TITLE", { source: 0, line: -1, column: 1, length: 1 }]],
      sources: ["ERB/TITLE.ERB"],
      approximations: [],
      execution: { functions: [], builtins: [], specialCapabilities: [] },
    }),
  /invalid Brera inspection response/,
);
assert.equal(
  assertResponse({
    type: "loaded",
    artifact: null,
    cacheHit: false,
    consoleDisplay,
    stats: {
      sourceCount: 1,
      sourceBytes: 12,
      functionCount: 1,
      callableFunctions: 1,
      skippedFunctions: 0,
      instructionCount: 2,
    },
    skippedFunctions: [],
    sourceOrder: [0],
    diagnostics: [
      {
        severity: "warning",
        code: "W_BUILTIN_DEPRECATED",
        message: "MOUSESKIP is deprecated; use MESSKIP instead",
        span: { source: 0, line: 1, column: 1, length: 11 },
      },
    ],
  }).type,
  "loaded",
);
assert.equal(
  assertResponse({
    type: "compileFailed",
    diagnostics: [
      {
        severity: "error",
        code: "E_PARSE",
        message: "invalid syntax",
        span: { source: 0, line: 2, column: 1, length: 3 },
      },
    ],
    sourceOrder: [0],
  }).type,
  "compileFailed",
);
assert.equal(
  assertResponse({
    type: "reloadPrepared",
    transactionId: 1,
    artifact: null,
    cacheHit: false,
    consoleDisplay: {
      windowX: 640,
      windowY: 360,
      fontSize: 16,
      lineHeight: 20,
      sizableWindow: true,
      fontName: "Brera Mono",
      drawLineString: "=-",
      buttonWrap: true,
      legacyLinefeed: true,
      maxLog: 500,
      useMouse: false,
      useKeyMacro: false,
      foregroundColor: 0xffffff,
      backgroundColor: 0,
    },
    diagnostics: [],
    stats: {
      sourceCount: 1,
      sourceBytes: 12,
      functionCount: 1,
      callableFunctions: 1,
      skippedFunctions: 0,
      instructionCount: 2,
    },
    skippedFunctions: [],
    sourceOrder: [0],
  }).type,
  "reloadPrepared",
);
assert.throws(
  () =>
    assertResponse({
      type: "loaded",
      artifact: null,
      cacheHit: false,
      consoleDisplay: {
        windowX: 760,
        windowY: 480,
        fontSize: 18,
        lineHeight: 19,
        sizableWindow: true,
        fontName: "ＭＳ ゴシック",
        drawLineString: 1,
        buttonWrap: false,
        legacyLinefeed: false,
        maxLog: 5000,
        useMouse: true,
        useKeyMacro: true,
        foregroundColor: 0xc0c0c0,
        backgroundColor: 0,
      },
      diagnostics: [],
      stats: {
        sourceCount: 1,
        sourceBytes: 12,
        functionCount: 1,
        callableFunctions: 1,
        skippedFunctions: 0,
        instructionCount: 2,
      },
      skippedFunctions: [],
    }),
  /invalid Brera loaded response/,
);
assert.equal(
  assertResponse({
    type: "reloadRejected",
    reason: "hot reload program layout is incompatible",
    issues: [
      {
        kind: "variable",
        index: 7,
        current: "VALUE[2]",
        candidate: "VALUE[3]",
      },
    ],
    artifact: null,
    cacheHit: false,
    diagnostics: [],
    stats: {
      sourceCount: 1,
      sourceBytes: 12,
      functionCount: 1,
      callableFunctions: 1,
      skippedFunctions: 0,
      instructionCount: 2,
    },
    skippedFunctions: [],
    sourceOrder: [0],
  }).type,
  "reloadRejected",
);
assert.throws(
  () => assertResponse({ type: "compileFailed", diagnostics: [] }),
  /invalid Brera compileFailed response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "reloadRejected",
      reason: "incompatible",
      issues: [{ kind: "variable", index: -1, current: null, candidate: null }],
      artifact: null,
      cacheHit: false,
      diagnostics: [],
    }),
  /invalid Brera reloadRejected response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "loaded",
      artifact: null,
      cacheHit: false,
      diagnostics: [{ severity: "warning" }],
    }),
  /invalid Brera loaded response/,
);
assert.equal(
  assertWorkerReady({ type: "workerReady", protocol: PROTOCOL_VERSION }).protocol,
  PROTOCOL_VERSION,
);
assert.throws(() => assertWorkerReady({ type: "workerReady", protocol: "2" }), /ready message/);
assert.throws(() => assertWorkerReady({ type: "workerReady", protocol: 3 }), /ready message/);
assert.throws(() => assertResponse({ type: "ready", protocol: 3 }), /ready response/);
assert.equal(
  assertRequest({
    type: "hostResponse",
    id: 1n,
    response: {
      type: "asyncTask",
      status: 2,
      value: { type: "int", value: 42n },
      error: null,
      timedOut: false,
    },
  }).type,
  "hostResponse",
);
assert.equal(
  assertRequest({
    type: "taskHostResponse",
    id: 2n,
    response: { type: "integer", value: 42n },
  }).type,
  "taskHostResponse",
);
assert.equal(
  assertResponse({
    type: "taskHostRequest",
    id: 2n,
    request: { kind: "sharedMemoryRead", handle: 1, index: 0, raw: false },
  }).type,
  "taskHostRequest",
);
assert.throws(
  () =>
    assertResponse({
      type: "taskHostRequest",
      id: 2n,
      request: { kind: "sharedMemoryRead", handle: -1, index: 0, raw: false },
    }),
  /invalid Brera taskHostRequest response/,
);
assert.throws(
  () =>
    assertRequest({
      type: "hostResponse",
      id: 1n,
      response: {
        type: "asyncTask",
        status: 2,
        value: null,
        error: null,
      },
    }),
  /invalid Brera hostResponse request/,
);
assert.equal(
  assertWorkerMessage({ id: 1, packet: new ArrayBuffer(0) }).id,
  1,
);
assert.throws(
  () => assertWorkerMessage({ id: 0, packet: new Uint8Array() }),
  /worker message/,
);
for (const request of [
  { kind: "audio", command: "launchProcess", path: null, value: null },
  { kind: "graphics", command: "eval", arguments: [] },
  { kind: "textBox", command: "move", text: null },
  { kind: "textBox", command: "set", text: 1 },
  { kind: "textBoxPosition", x: null, y: 0, width: 100 },
  { kind: "timer", milliseconds: -1 },
  { kind: "timer", milliseconds: 0x1_0000_0000 },
  { kind: "readDataFile", path: "sav/var.dat", fileType: -1 },
  { kind: "setBackgroundImage", name: "BG", depth: 1n << 63n, opacity: 255n },
  { kind: "setBackgroundImage", name: "BG", depth: 0n, opacity: null },
  { kind: "asyncStart", function: "TASK", arguments: [{ type: "bad" }] },
  { kind: "asyncStatus", handle: -1 },
  { kind: "asyncWait", handle: 1, timeoutMs: -1 },
  { kind: "asyncCancel", handle: 0x1_0000_0000 },
  { kind: "unknown" },
]) {
  assert.throws(
    () =>
      assertResponse({
        type: "event",
        event: { type: "hostRequest", id: 1n, request },
      }),
    /invalid Brera event response/,
  );
}
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 1n,
      request: {
        kind: "graphics",
        command: "drawLine",
        arguments: [{ type: "int", value: 1n }],
      },
    },
  }).type,
  "event",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 2n,
      request: {
        kind: "writeSaveData",
        path: "sav/save00.sav",
        binary: false,
        utf8: true,
        compressed: false,
        document: {
          code: 1n,
          version: 2n,
          description: "slot",
          characters: [],
          variables: [
            {
              key: "FLAG",
              value: {
                type: "intArray",
                value: { dimensions: [1], values: [3n] },
              },
            },
          ],
        },
      },
    },
  }).type,
  "event",
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 2n,
        request: {
          kind: "writeSaveData",
          path: "sav/save00.sav",
          document: { code: 1n, version: 2n, description: "slot" },
        },
      },
    }),
  /invalid Brera event response/,
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 3n,
      request: { kind: "listFiles", path: "dat", recursive: false },
    },
  }).event.request.path,
  "dat",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 4n,
      request: { kind: "lineString", pattern: "-=" },
    },
  }).event.request.pattern,
  "-=",
);
assert.equal(
  assertResponse({
    type: "event",
    event: {
      type: "hostRequest",
      id: 5n,
      request: { kind: "deleteFile", path: "sav/save01.sav" },
    },
  }).event.request.path,
  "sav/save01.sav",
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 5n,
        request: { kind: "deleteFile", path: 1 },
      },
    }),
  /invalid Brera event response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 4n,
        request: { kind: "lineString", pattern: 1 },
      },
    }),
  /invalid Brera event response/,
);
assert.throws(
  () =>
    assertResponse({
      type: "event",
      event: {
        type: "hostRequest",
        id: 3n,
        request: { kind: "listFiles", path: null, recursive: false },
      },
    }),
  /invalid Brera event response/,
);

let seed = 0x5eed1234;
for (let sample = 0; sample < 1_000; sample += 1) {
  seed = (Math.imul(seed, 1_664_525) + 1_013_904_223) >>> 0;
  const bytes = new Uint8Array(seed % 128);
  for (let index = 0; index < bytes.length; index += 1) {
    seed = (Math.imul(seed, 1_664_525) + 1_013_904_223) >>> 0;
    bytes[index] = seed & 0xff;
  }
  try {
    assertResponse(decodePacket(bytes));
  } catch {
    // A malformed packet must be rejected without escaping the harness.
  }
}

console.log("protocol ok");
