import assert from "node:assert/strict";
import { build } from "esbuild";

const bundle = await build({
  stdin: {
    contents: `export { WebDavFileProvider } from "./web/runtime/provider-webdav.ts"; export { isWriteUncertain } from "./web/runtime/provider-types.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "provider-webdav-response-body-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "browser",
  write: false,
});
const { WebDavFileProvider, isWriteUncertain } = await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`,
);

function hangingResponse(status, headers = {}) {
  let cancelled = false;
  const response = new Response(new ReadableStream({
    start(controller) { controller.enqueue(Uint8Array.of(1)); },
    cancel() { cancelled = true; },
  }), { status, headers });
  return { response, cancelled: () => cancelled };
}

function completeResponse(status, headers = {}, data = Uint8Array.of(1)) {
  return new Response(data, { status, headers });
}

async function scenario(action, responses) {
  let calls = 0;
  globalThis.fetch = async () => {
    const next = responses[calls++];
    if (!next) throw new Error(`unexpected fetch ${calls}`);
    return next.response ?? next;
  };
  let error = null;
  let value;
  try {
    value = await action();
  } catch (reason) {
    error = reason;
  }
  return { calls, error, value, responses };
}

const provider = () => new WebDavFileProvider("https://example.invalid/project/");
const data = Uint8Array.of(9);

{
  const native = hangingResponse(507, { "x-brera-error": "directory-listing-too-large" });
  const result = await scenario(() => provider().list("ERB"), [native]);
  assert.match(result.error.message, /Directory listing ERB exceeds the native launcher limit/);
  assert.equal(native.cancelled(), true);
  const generic = hangingResponse(507);
  const remote = await scenario(() => provider().list("ERB"), [generic]);
  assert.match(remote.error.message, /WebDAV PROPFIND 507 for ERB/);
  assert.equal(generic.cancelled(), true);
}

{
  const writer = provider();
  const initial = await scenario(() => writer.readFileForWriteWithReceipt("file"), [completeResponse(200, { etag: '"old"' }, Uint8Array.of(1))]);
  assert.ok(initial.value.receipt);
  let sent;
  globalThis.fetch = async (_url, init = {}) => {
    sent = init;
    return new Response(null, { status: 204, headers: { etag: '"new"' } });
  };
  assert.equal(await writer.writeFileIfUnchanged("file", data, initial.value.data, undefined, initial.value.receipt), true);
  assert.equal(sent.method, "PUT");
  assert.equal(sent.headers["If-Match"], '"old"');
}

{
  const writer = provider();
  const initial = await scenario(() => writer.readFileForWriteWithReceipt("file"), [completeResponse(200, { etag: '"old"' }, Uint8Array.of(1))]);
  initial.value.data[0] = 2;
  const result = await scenario(() => writer.writeFileIfUnchanged("file", data, initial.value.data, undefined, initial.value.receipt), [completeResponse(200, { etag: '"old"' }, Uint8Array.of(1))]);
  assert.equal(result.value, false);
  assert.equal(result.calls, 1);
}

{
  const writer = provider();
  const initial = await scenario(() => writer.readFileForWriteWithReceipt("file"), [completeResponse(200, { etag: '"old"' }, Uint8Array.of(1))]);
  const result = await scenario(() => writer.writeFileIfUnchanged("file", data, initial.value.data, undefined, initial.value.receipt), [new Response(null, { status: 412 })]);
  assert.equal(result.value, false);
  assert.equal(result.calls, 1);
}

{
  const writer = provider();
  const initial = await scenario(() => writer.readFileForWriteWithReceipt("file"), [completeResponse(200, { etag: 'W/"old"' }, Uint8Array.of(1))]);
  assert.equal(initial.value.receipt, undefined);
  const result = await scenario(() => writer.writeFileIfUnchanged("file", data, initial.value.data, undefined, initial.value.receipt), [completeResponse(200, { etag: 'W/"old"' }, Uint8Array.of(1))]);
  assert.match(result.error?.message ?? "", /strong ETag/);
  assert.equal(result.calls, 1);
}

{
  const body = hangingResponse(404);
  const result = await scenario(() => provider().list("missing"), [body]);
  assert.deepEqual(result.value, []);
  assert.equal(body.cancelled(), true);
}

{
  const body = hangingResponse(500);
  const result = await scenario(() => provider().list("broken"), [body]);
  assert.match(result.error?.message ?? "", /PROPFIND 500/);
  assert.equal(body.cancelled(), true);
}

{
  const body = hangingResponse(500);
  const result = await scenario(() => provider().writeFile("dir/file", data), [body]);
  assert.match(result.error?.message ?? "", /MKCOL 500/);
  assert.equal(body.cancelled(), true);
}

{
  const mkcol = hangingResponse(201);
  const put = hangingResponse(201, { etag: '"new"' });
  const result = await scenario(() => provider().writeFile("dir/file", data), [mkcol, put]);
  assert.equal(result.error, null);
  assert.equal(mkcol.cancelled(), true);
  assert.equal(put.cancelled(), true);
}

{
  const mkcol = hangingResponse(405);
  const put = completeResponse(201);
  const result = await scenario(() => provider().writeFile("dir/file", data), [mkcol, put]);
  assert.equal(result.error, null);
  assert.equal(mkcol.cancelled(), true);
}

{
  const body = hangingResponse(500);
  const result = await scenario(() => provider().writeFile("file", data), [body]);
  assert.match(result.error?.message ?? "", /PUT 500/);
  assert.equal(isWriteUncertain(result.error), true);
  assert.equal(body.cancelled(), true);
}

{
  const writer = provider();
  globalThis.fetch = async () => { throw new TypeError("network failure"); };
  let error;
  try { await writer.writeFile("file", data); } catch (reason) { error = reason; }
  assert.equal(isWriteUncertain(error), true);
}

{
  const body = hangingResponse(404);
  const result = await scenario(() => provider().writeFileIfUnchanged("file", data, data), [body]);
  assert.equal(result.value, false);
  assert.equal(body.cancelled(), true);
}

{
  const current = completeResponse(200, { etag: '"old"' }, data);
  const body = hangingResponse(412);
  const result = await scenario(
    () => provider().writeFileIfUnchanged("file", data, data),
    [current, body],
  );
  assert.equal(result.value, false);
  assert.equal(body.cancelled(), true);
}

{
  const current = completeResponse(200, { etag: 'W/"old"' }, data);
  const result = await scenario(() => provider().writeFileIfUnchanged("file", data, data), [current]);
  assert.equal(result.calls, 1);
  assert.equal(result.error?.name, "ConditionalWriteUnsupportedError");
  assert.match(result.error?.message ?? "", /strong ETag/);
}

{
  const current = completeResponse(200, { etag: 'W/"old"' }, Uint8Array.of(8));
  const result = await scenario(() => provider().writeFileIfUnchanged("file", data, data), [current]);
  assert.equal(result.calls, 1);
  assert.equal(result.value, false);
}

{
  const mkcol = hangingResponse(405);
  const body = hangingResponse(412);
  const result = await scenario(() => provider().writeFileIfMissing("dir/file", data), [mkcol, body]);
  assert.equal(result.value, false);
  assert.equal(mkcol.cancelled(), true);
  assert.equal(body.cancelled(), true);
}

{
  const body = hangingResponse(404);
  const result = await scenario(() => provider().deleteFileIfUnchanged("file", data), [body]);
  assert.equal(result.value, false);
  assert.equal(body.cancelled(), true);
}

{
  let consumed = false;
  const current = new Response(new ReadableStream({
    pull(controller) {
      consumed = true;
      controller.enqueue(data);
      controller.close();
    },
  }), { status: 200 });
  const result = await scenario(() => provider().deleteFileIfUnchanged("file", data), [current]);
  assert.match(result.error?.message ?? "", /did not provide an ETag/);
  assert.equal(consumed, true);
}

{
  const body = hangingResponse(404);
  const result = await scenario(() => provider().deleteFile("file"), [body]);
  assert.equal(result.error, null);
  assert.equal(body.cancelled(), true);
}

{
  const writer = provider();
  const put = completeResponse(201, { etag: '"written"' });
  const initial = await scenario(() => writer.writeFileIfMissing("file", data), [put]);
  assert.equal(initial.value, true);
  const body = hangingResponse(412);
  const result = await scenario(() => writer.restoreFileIfOwned("file", data, data), [body]);
  assert.equal(result.value, false);
  assert.equal(body.cancelled(), true);
}

{
  const writer = provider();
  const put = completeResponse(201, { etag: 'W/"written"' });
  const initial = await scenario(() => writer.writeFileIfMissing("file", data), [put]);
  assert.equal(initial.value, true);
  const result = await scenario(() => writer.restoreFileIfOwned("file", data, data), []);
  assert.equal(result.value, false);
  assert.equal(result.calls, 0);
}

{
  const body = hangingResponse(503);
  const result = await scenario(() => provider().writeFileIfMissing("file", data), [body]);
  assert.match(result.error?.message ?? "", /PUT 503/);
  assert.equal(isWriteUncertain(result.error), true);
  assert.equal(body.cancelled(), true);
}

{
  const body = hangingResponse(403);
  const result = await scenario(() => provider().writeFileIfMissing("file", data), [body]);
  assert.match(result.error?.message ?? "", /PUT 403/);
  assert.equal(isWriteUncertain(result.error), false);
  assert.equal(body.cancelled(), true);
}

console.log("provider WebDAV response body cleanup ok");
