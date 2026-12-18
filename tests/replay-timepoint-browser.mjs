import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { decode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-timepoint-");
const html = await readFile("brera.html");
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html", "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp" });
  response.end(html);
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
const setup = async (source, offset) => {
  const page = await browser.newPage();
  if (offset) await page.addInitScript((value) => {
    const OriginalDate = Date;
    globalThis.Date = class extends OriginalDate {
      constructor(...args) { super(...(args.length ? args : [OriginalDate.now() + value])); }
      static now() { return OriginalDate.now() + value; }
    };
  }, offset);
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(text => {
    const file = { kind: "file", name: "MAIN.ERB", async getFile() { return new File([text], this.name, { lastModified: 1 }); } };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "timepoint-fixture",
      async getFileHandle(name) { if (name === file.name) return file; throw new DOMException("missing", "NotFoundError"); },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  }, source);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 30_000 });
  return page;
};
const submit = async (page, expected) => {
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(text => document.querySelector("#console")?.textContent.includes(text) && document.querySelector("#status")?.dataset.inputKind === "integer", expected, { timeout: 30_000 });
};
const readReplaySnapshot = async (path) => {
  const replay = decode(gunzipSync(await readFile(path)), { useBigInt64: true });
  const snapshot = decode(replay.runtime, { useBigInt64: true });
  assert.equal(snapshot.kind, "brera-runtime-snapshot");
  return snapshot;
};
const importReplay = async (page, path) => {
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-file").setInputFiles(path);
  await assertReplayImport(page, undefined, 45_000);
  await page.locator("#close-editor").click();
};
try {
  for (const baseline of [false, true]) {
    const first = 'LOCAL = DT_ROW_ADD("db")\nPRINTFORML first={LOCAL}\n';
    const next = 'LOCAL:1 = DT_ROW_ADD("db")\nPRINTFORML next={LOCAL:1} greater={LOCAL:1 > LOCAL}\nRESULT = DT_SELECT("db",, "id ASC", IDS)\nPRINTFORML olderFirst={IDS:0 == LOCAL}\nINPUT\nRETURN\n';
    const source = `#DIM IDS, 2\n@SYSTEM_TITLE\nRESULT = DT_CREATE("db")\n${baseline ? first : ""}INPUT\n${baseline ? "PRINTL STEP\n" : first}INPUT\n${next}`;
    const future = await setup(source, 86_400_000);
    await future.locator("#open-editor").click();
    await future.locator("#editor-tab-diagnostics-btn").click();
    await future.locator("#editor-replay-record").click();
    await future.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
    await future.locator("#close-editor").click();
    await submit(future, baseline ? "STEP" : "first=");
    await future.locator("#open-editor").click();
    await future.locator("#editor-tab-diagnostics-btn").click();
    const download = future.waitForEvent("download");
    await future.locator("#editor-replay-export").click();
    const path = join(directory, `${baseline}.brera-replay`);
    await (await download).saveAs(path);
    assert.equal(typeof (await readReplaySnapshot(path)).timePoint, "bigint", "new replay must preserve its time point");
    await future.close();

    const current = await setup(source, 0);
    await importReplay(current, path);
    await submit(current, "olderFirst=");
    assert.match(await current.locator("#console").innerText(), /greater=1[\s\S]*olderFirst=1/);
    await current.close();

    const earlier = await setup(source, 0);
    const fixture = `tests/fixtures/replay-timepoint${baseline ? "-baseline" : ""}-v1.brera-replay`;
    assert.equal(Object.hasOwn(await readReplaySnapshot(fixture), "timePoint"), false, "older replay must omit the time point");
    await importReplay(earlier, fixture);
    await earlier.close();
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
  await rm(directory, { recursive: true, force: true });
}
console.log("replay timepoint browser ok");
