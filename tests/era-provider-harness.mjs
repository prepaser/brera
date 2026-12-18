import assert from "node:assert/strict";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { createServer } from "node:http";

import { createFileSystemAccessHarness, installLocalPicker } from "./lib/era-provider-harness.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";
import { launchChromium } from "./lib/browser.mjs";
import { createWorkerHeapTrace, installWorkerHeapTrace } from "./lib/load-heap-trace.mjs";
import { isSavePath, SAVE_PATH_URL_PATTERN } from "./lib/save-path.mjs";

async function writableContract(directory, prefix = "contract") {
  const bytes = async (name) => [...new Uint8Array(await (await directory.getFileHandle(name)).getFile().then((file) => file.arrayBuffer()))];
  const replace = async (name, value) => {
    const writable = await (await directory.getFileHandle(name, { create: true })).createWritable();
    await writable.write(Uint8Array.from(value));
    await writable.close();
  };
  const result = {};

  const overwrite = `${prefix}-overwrite.bin`;
  await replace(overwrite, [1, 2, 3, 4, 5]);
  let writable = await (await directory.getFileHandle(overwrite)).createWritable();
  await writable.write(Uint8Array.of(8, 9));
  await writable.close();
  result.overwrite = await bytes(overwrite);

  const preserve = `${prefix}-preserve.bin`;
  await replace(preserve, [1, 2, 3, 4, 5]);
  writable = await (await directory.getFileHandle(preserve)).createWritable({ keepExistingData: true });
  await writable.write(Uint8Array.of(8, 9));
  await writable.close();
  result.preserve = await bytes(preserve);

  const layout = `${prefix}-layout.bin`;
  await replace(layout, [10, 11, 12, 13]);
  writable = await (await directory.getFileHandle(layout)).createWritable({ keepExistingData: true });
  await writable.seek(2);
  await writable.truncate(1);
  await writable.write(Uint8Array.of(99));
  await writable.truncate(5);
  await writable.seek(7);
  await writable.write(Uint8Array.of(77));
  await writable.close();
  result.layout = await bytes(layout);

  const aborted = `${prefix}-abort.bin`;
  await replace(aborted, [4, 5]);
  writable = await (await directory.getFileHandle(aborted)).createWritable({ keepExistingData: true });
  await writable.write(Uint8Array.of(0));
  await writable.abort();
  result.abort = await bytes(aborted);
  return result;
}

const project = await makeWorkspaceTemp("brera-provider-source-");
let writableProbe;
try {
  await writeFile(join(project, "MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n");
  await mkdir(join(project, "sav"));
  await writeFile(join(project, "sav", "global.sav"), "distribution save");

  const harness = await createFileSystemAccessHarness({
    projectPath: project,
    maskSourceSaves: true,
  });
  try {
    const root = [];
    for await (const [name] of harness.directory.entries()) root.push(name);
    assert.deepEqual(root, ["MAIN.ERB"]);
    const source = await harness.directory.getFileHandle("MAIN.ERB");
    assert.equal(harness.stats().readCount, 0);
    assert.equal(await (await source.getFile()).text(), "@SYSTEM_TITLE\nRETURN\n");
    assert.equal(harness.stats().readCount, 1);

    const saveDirectory = await harness.directory.getDirectoryHandle("sav", { create: true });
    const save = await saveDirectory.getFileHandle("global.sav", { create: true });
    const writable = await save.createWritable();
    await writable.write("scenario save");
    await writable.close();
    assert.equal(await (await save.getFile()).text(), "scenario save");
    assert.equal(harness.stats().writeCount, 1);
    writableProbe = await writableContract(harness.directory, "contract");
    assert.deepEqual(writableProbe, {
      overwrite: [8, 9],
      preserve: [8, 9, 3, 4, 5],
      layout: [10, 99, 0, 0, 0, 0, 0, 77],
      abort: [4, 5],
    });
  } finally {
    await harness.dispose();
  }
} finally {
  await rm(project, { recursive: true, force: true });
}

const server = createServer((_, response) => response.end("fixture"));
let browser;
try {
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  browser = await launchChromium();
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}`);
  const pickerProject = await makeWorkspaceTemp("brera-provider-picker-");
  let pickerHarness;
  let fakeDirectory;
  let nativeDirectory;
  const nativeDirectoryName = `brera-writable-contract-${crypto.randomUUID()}`;
  try {
    pickerHarness = await installLocalPicker(page, { projectPath: pickerProject, overlay: "memory" });
    fakeDirectory = await page.evaluateHandle(() => globalThis.__BRERA_TEST_DIRECTORY__);
    const fakeWritableProbe = await page.evaluate(writableContract, fakeDirectory);

    nativeDirectory = await page.evaluateHandle(async (name) => {
      const root = await navigator.storage.getDirectory();
      return root.getDirectoryHandle(name, { create: true });
    }, nativeDirectoryName);
    const nativeWritableProbe = await page.evaluate(writableContract, nativeDirectory);
    assert.deepEqual(fakeWritableProbe, writableProbe);
    assert.deepEqual(nativeWritableProbe, writableProbe);
  } finally {
    await fakeDirectory?.dispose();
    await nativeDirectory?.dispose();
    await pickerHarness?.dispose();
    await page.evaluate(async (name) => {
      const root = await navigator.storage.getDirectory();
      await root.removeEntry(name, { recursive: true });
    }, nativeDirectoryName).catch(() => undefined);
    await rm(pickerProject, { recursive: true, force: true });
  }
  const intercepted = [];
  const guard = async (route) => {
    const path = new URL(route.request().url()).pathname;
    assert.ok(isSavePath(decodeURIComponent(path)), path);
    intercepted.push(path);
    await route.fulfill({ status: 404, body: "" });
  };
  await page.context().route(SAVE_PATH_URL_PATTERN, guard);
  const hidden = ["/sav/slot.sav", "/%53%41%56/slot.sav", "/dir%2f%73av/slot.sav", "/%47LOBAL%2eESAV%2egz", "/save%31%32.dat"];
  const visible = ["/ERB/source.erb", "/ERB/%ED%95%9C%EA%B8%80.erb", "/source.erb?redirect=/sav/slot.sav", "/global.sav/nested.erb"];
  for (const [paths, expected] of [[hidden, 404], [visible, 200]]) {
    for (const path of paths) {
      assert.equal(await page.evaluate(async (path) => (await fetch(path)).status, path), expected, path);
    }
  }
  assert.deepEqual(intercepted, hidden);
  await page.context().unroute(SAVE_PATH_URL_PATTERN, guard);
  assert.equal(await page.evaluate(async () => (await fetch("/sav/slot.sav")).status), 200);

  let heapPage;
  let heapWatcher;
  try {
    heapPage = await browser.newPage();
    const trace = {
      active: true,
      workerJsHeap: createWorkerHeapTrace(),
      mainJsHeap: createWorkerHeapTrace(),
    };
    heapWatcher = await installWorkerHeapTrace(heapPage, trace);
    await heapPage.goto(`http://127.0.0.1:${server.address().port}`);
    await heapPage.evaluate(() => {
      globalThis.heapProbeMain = new ArrayBuffer(16 * 1024 * 1024);
      const source = "globalThis.heapProbeWorker = new ArrayBuffer(32 * 1024 * 1024); setInterval(() => {}, 1000);";
      const url = URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
      globalThis.heapProbe = new Worker(url);
      URL.revokeObjectURL(url);
    });
    const deadline = performance.now() + 5_000;
    while ((trace.mainJsHeap.backingStorageSize.peak < 16 * 1024 * 1024
      || trace.workerJsHeap.backingStorageSize.peak < 32 * 1024 * 1024)
      && performance.now() < deadline) {
      await heapPage.waitForTimeout(50);
    }
    assert.ok(trace.mainJsHeap.samples > 0, "main heap probe produced no samples");
    assert.ok(trace.workerJsHeap.samples > 0, "worker heap probe produced no samples");
    assert.ok(trace.mainJsHeap.backingStorageSize.peak >= 16 * 1024 * 1024, "main heap backing storage was not observed");
    assert.ok(trace.workerJsHeap.backingStorageSize.peak >= 32 * 1024 * 1024, "worker heap backing storage was not observed");
    assert.equal(trace.mainJsHeap.errors, 0);
    assert.equal(trace.workerJsHeap.errors, 0);
    const samples = [trace.mainJsHeap.samples, trace.workerJsHeap.samples];
    await heapWatcher.dispose();
    assert.equal(trace.workerJsHeap.activeWorkers, 0);
    await heapPage.waitForTimeout(1_200);
    assert.deepEqual(
      [trace.mainJsHeap.samples, trace.workerJsHeap.samples],
      samples,
      "heap probe continued after dispose",
    );
  } finally {
    await heapWatcher?.dispose();
    await heapPage?.close();
  }
} finally {
  try {
    await browser?.close();
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

console.log("ERA provider harness ok");
