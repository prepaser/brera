import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-source-transfer-");
try {
  const outfile = join(directory, "transfer.mjs");
  await build({ entryPoints: ["web/runtime/compile-source-transfer.ts"], outfile,
    bundle: true, format: "esm", platform: "node", target: "node22" });
  const { COMPILE_SOURCE_CHUNK_BYTES: limit, sourceChunk, decodeSourceChunk,
    isCompileSourceRequest, hashSourceChunk, CompileSourceReader, takePacketBuffer } = await import(pathToFileURL(outfile));
  const oversized = new Uint8Array(4096);
  oversized.set([1, 2, 3]);
  const packet = takePacketBuffer(oversized.subarray(0, 3));
  assert.equal(packet.byteLength, 3);
  assert.deepEqual([...new Uint8Array(packet)], [1, 2, 3]);
  if (typeof ArrayBuffer.prototype.transferToFixedLength === "function") assert.equal(oversized.byteLength, 0);
  const shared = Uint8Array.of(4, 5, 6);
  assert.deepEqual([...new Uint8Array(takePacketBuffer(shared.subarray(1)))], [5, 6]);
  assert.deepEqual([...shared], [4, 5, 6]);
  assert.equal(await hashSourceChunk(new ArrayBuffer(0)),
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
  const request = { type: "compileSourceRequest", id: 1, index: 0, offset: 0 };
  for (const source of ["", "a\0한글😀", "\ufeffA\ufeff", "a\0한글\ud800x\udc00", "x".repeat(limit / 2 - 1) + "😀z", "\ufeff한글😀"]) {
    let offset = 0;
    let result = "";
    do {
      const next = { ...request, offset };
      const chunk = sourceChunk(source, next);
      const received = structuredClone(chunk, { transfer: [chunk.data] });
      assert.equal(chunk.data.byteLength, 0);
      const decoded = decodeSourceChunk(received, next);
      assert.equal(decoded.codeUnits, source.length);
      assert.ok(decoded.bytes <= limit);
      result += decoded.text;
      offset += decoded.bytes;
    } while (offset < source.length * 2);
    assert.equal(result, source);
  }
  for (const invalid of [null, {}, { ...request, id: 0 }, { ...request, index: -1 },
    { ...request, offset: 1 }, { ...request, offset: NaN }, { ...request, id: Infinity }]) {
    assert.equal(isCompileSourceRequest(invalid), false);
    assert.throws(() => sourceChunk("x", invalid));
  }
  const chunk = sourceChunk("abc", request);
  for (const invalid of [{ ...chunk, id: 2 }, { ...chunk, index: 1 },
    { ...chunk, offset: limit }, { ...chunk, codeUnits: -1 },
    { ...chunk, codeUnits: 2 ** 30 }, { ...chunk, data: new ArrayBuffer(5) },
    { ...chunk, data: new ArrayBuffer(8) }]) {
    assert.throws(() => decodeSourceChunk(invalid, request));
  }
  assert.throws(() => sourceChunk("x", { ...request, offset: limit }));
  assert.throws(() => sourceChunk("x".repeat(limit / 2), { ...request, offset: limit }));
  const texts = ["", "x".repeat(limit / 2 - 1) + "😀\ud800"];
  const reader = new CompileSourceReader(4, texts.length, (req) => {
    const chunk = sourceChunk(texts[req.index], req);
    void hashSourceChunk(chunk.data).then((checksum) => reader.receive({ ...chunk, checksum }));
  });
  assert.equal(await reader.read(0), "");
  assert.equal(await reader.read(1), texts[1]);
  assert.equal(await reader.read(1), texts[1]);
  await assert.rejects(reader.read(2), /index is out of bounds/);
  reader.close();
  await assert.rejects(reader.read(0), /closed/);
  const blocked = new CompileSourceReader(5, 1, () => {});
  const pendingRead = blocked.read(0);
  await assert.rejects(blocked.read(0), /already pending/);
  blocked.close(new Error("cancelled"));
  await assert.rejects(pendingRead, /cancelled/);
  const corrupt = new CompileSourceReader(6, 1, (req) => {
    queueMicrotask(() => corrupt.receive({ ...sourceChunk("x", req), checksum: "bad" }));
  });
  await assert.rejects(corrupt.read(0), /checksum mismatch/);
  corrupt.close();
  const batchedTexts = ["first", "second", "third"];
  const batchedRequests = [];
  const batched = new CompileSourceReader(7, batchedTexts.length, (req) => {
    batchedRequests.push(req);
    const chunks = batchedTexts.slice(req.index).map((source, index) => {
      const chunk = sourceChunk(source, { ...req, id: 7, index: req.index + index, offset: 0 });
      return hashSourceChunk(chunk.data).then((checksum) => ({ ...chunk, checksum }));
    });
    Promise.all(chunks).then((resolved) => batched.receive({
      type: "compileSourceBatch", id: 7, chunks: resolved,
    }));
  });
  assert.equal(await batched.read(0), "first");
  assert.equal(await batched.read(1), "second");
  assert.equal(await batched.read(2), "third");
  assert.deepEqual(batchedRequests.map(({ index, offset }) => [index, offset]), [[0, 0]]);
  batched.close();
  const skippedRequests = [];
  const skippedBatch = new CompileSourceReader(9, batchedTexts.length, (req) => {
    skippedRequests.push(req);
    const chunks = batchedTexts.slice(req.index).map((source, index) => {
      const chunk = sourceChunk(source, { ...req, id: 9, index: req.index + index, offset: 0 });
      return hashSourceChunk(chunk.data).then((checksum) => ({ ...chunk, checksum }));
    });
    Promise.all(chunks).then((resolved) => skippedBatch.receive({
      type: "compileSourceBatch", id: 9, chunks: resolved,
    }));
  });
  assert.equal(await skippedBatch.read(0), "first");
  assert.equal(await skippedBatch.read(2), "third");
  assert.deepEqual(skippedRequests.map(({ index, offset }) => [index, offset]), [[0, 0], [2, 0]]);
  skippedBatch.close();
  const badFuture = new CompileSourceReader(10, batchedTexts.length, (req) => {
    const current = sourceChunk("first", { ...req, id: 10 });
    const future = sourceChunk("second", { ...req, id: 10, index: 1 });
    void Promise.all([hashSourceChunk(current.data), hashSourceChunk(future.data)]).then(([checksum]) => {
      badFuture.receive({ type: "compileSourceBatch", id: 10, chunks: [
        { ...current, checksum }, { ...future, checksum: "bad" },
      ] });
    });
  });
  await assert.rejects(badFuture.read(0), /checksum mismatch/);
  badFuture.close();
  const abortChunk = sourceChunk("cancel during validation", request);
  const abortChecksum = await hashSourceChunk(abortChunk.data);
  let releaseDigest;
  let notifyDigest;
  const digestGate = new Promise((resolve) => { releaseDigest = resolve; });
  const digestStarted = new Promise((resolve) => { notifyDigest = resolve; });
  const originalDigest = crypto.subtle.digest;
  const abortReader = new CompileSourceReader(1, 1, () => {
    abortReader.receive({ type: "compileSourceBatch", id: 1,
      chunks: [{ ...abortChunk, checksum: abortChecksum }] });
  });
  try {
    crypto.subtle.digest = async function (...args) {
      notifyDigest();
      await digestGate;
      return originalDigest.apply(this, args);
    };
    const rejected = assert.rejects(abortReader.read(0), /cancelled during validation/);
    await digestStarted;
    abortReader.close(new Error("cancelled during validation"));
    releaseDigest();
    await rejected;
  } finally {
    releaseDigest();
    crypto.subtle.digest = originalDigest;
    abortReader.close();
  }
  console.log("compile source transfer ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
