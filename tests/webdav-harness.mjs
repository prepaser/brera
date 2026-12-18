import assert from "node:assert/strict";
import { mkdir, writeFile, rm } from "node:fs/promises";
import { join } from "node:path";

import { launchChromium } from "./lib/browser.mjs";
import { installWebDavRoute } from "./lib/era-provider-harness.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const projectPath = await makeWorkspaceTemp("brera-webdav-harness-");
let browser;
let context;
let page;
let harness;
try {
  await mkdir(join(projectPath, "ERB"));
  await writeFile(join(projectPath, "ERB", "MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n");
  await writeFile(join(projectPath, "emuera.config"), "Window width:800\n");
  browser = await launchChromium();
  context = await browser.newContext();
  page = await context.newPage();
  harness = await installWebDavRoute(page, {
    projectPath,
    url: "https://brera-provider.invalid/harness/",
  });
  const request = (path, init) => page.evaluate(async ({ url, init: requestInit }) => {
    const response = await fetch(url, requestInit);
    return {
      status: response.status,
      etag: response.headers.get("etag"),
      data: [...new Uint8Array(await response.arrayBuffer())],
    };
  }, { url: `${harness.url}${path}`, init });

  const temporary = await request("sav/harness.tmp", {
    method: "PUT",
    body: new Uint8Array([1, 2, 3]),
  });
  assert.equal(temporary.status, 204);
  assert.match(temporary.etag, /^"[0-9a-f]{64}"$/);
  assert.deepEqual((await request("sav/harness.tmp")).data, [1, 2, 3]);

  const moved = await request("sav/harness.tmp", {
    method: "MOVE",
    headers: {
      Destination: `${harness.url}sav/harness.sav`,
      Overwrite: "F",
      "If-Match": temporary.etag,
    },
  });
  assert.equal(moved.status, 201);
  assert.deepEqual((await request("sav/harness.sav")).data, [1, 2, 3]);
  assert.equal((await request("sav/harness.tmp")).status, 404);

  const conflicting = await request("sav/conflicting.tmp", {
    method: "PUT",
    body: new Uint8Array([4]),
  });
  const conflictMove = await request("sav/conflicting.tmp", {
    method: "MOVE",
    headers: {
      Destination: `${harness.url}sav/harness.sav`,
      Overwrite: "F",
      "If-Match": conflicting.etag,
    },
  });
  assert.equal(conflictMove.status, 412);
  assert.deepEqual((await request("sav/conflicting.tmp")).data, [4]);

  const conditionalPuts = await Promise.all([
    request("sav/conditional.sav", {
      method: "PUT",
      headers: { "If-None-Match": "*" },
      body: new Uint8Array([7]),
    }),
    request("sav/conditional.sav", {
      method: "PUT",
      headers: { "If-None-Match": "*" },
      body: new Uint8Array([8]),
    }),
  ]);
  assert.deepEqual(conditionalPuts.map(({ status }) => status).sort(), [204, 412]);

  const concurrentSources = await Promise.all([
    request("sav/concurrent-a.tmp", { method: "PUT", body: new Uint8Array([5]) }),
    request("sav/concurrent-b.tmp", { method: "PUT", body: new Uint8Array([6]) }),
  ]);
  const concurrentMoves = await Promise.all(concurrentSources.map((source, index) => request(
    `sav/concurrent-${index === 0 ? "a" : "b"}.tmp`,
    {
      method: "MOVE",
      headers: {
        Destination: `${harness.url}sav/concurrent.sav`,
        Overwrite: "F",
        "If-Match": source.etag,
      },
    },
  )));
  assert.deepEqual(concurrentMoves.map(({ status }) => status).sort(), [201, 412]);
  const conditionalPut = conditionalPuts.find(({ status }) => status === 204);
  assert.equal((await request("sav/conditional.sav", {
    method: "DELETE",
    headers: { "If-Match": conditionalPut.etag },
  })).status, 204);

  assert.equal((await request("sav/harness.sav", {
    method: "DELETE",
    headers: { "If-Match": conflicting.etag },
  })).status, 412);
  assert.equal((await request("sav/harness.sav", {
    method: "DELETE",
    headers: { "If-Match": temporary.etag },
  })).status, 204);
  assert.equal((await request("sav/harness.sav")).status, 404);
  console.log("webdav harness ok");
} finally {
  await harness?.cleanup().catch(() => undefined);
  await context?.close().catch(() => undefined);
  await browser?.close().catch(() => undefined);
  await rm(projectPath, { recursive: true, force: true });
}
