import assert from "node:assert/strict";
import { createServer } from "node:http";
import { deflateRawSync } from "node:zlib";
import { build, stop } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

function zip(entries) {
  const local = [];
  const central = [];
  let offset = 0;
  for (const [name, contents, method = 8] of entries) {
    const filename = Buffer.from(name);
    const input = Buffer.from(contents);
    const compressed = method === 8 ? deflateRawSync(input) : input;
    let crc = -1;
    for (const byte of input) {
      crc ^= byte;
      for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
    crc = (crc ^ -1) >>> 0;
    const header = Buffer.alloc(30);
    header.writeUInt32LE(0x04034b50, 0);
    header.writeUInt16LE(20, 4);
    header.writeUInt16LE(0x800, 6);
    header.writeUInt16LE(method, 8);
    header.writeUInt32LE(crc, 14);
    header.writeUInt32LE(compressed.length, 18);
    header.writeUInt32LE(input.length, 22);
    header.writeUInt16LE(filename.length, 26);
    local.push(header, filename, compressed);
    const record = Buffer.alloc(46);
    record.writeUInt32LE(0x02014b50, 0);
    record.writeUInt16LE(20, 4);
    record.writeUInt16LE(20, 6);
    record.writeUInt16LE(0x800, 8);
    record.writeUInt16LE(method, 10);
    record.writeUInt32LE(crc, 16);
    record.writeUInt32LE(compressed.length, 20);
    record.writeUInt32LE(input.length, 24);
    record.writeUInt16LE(filename.length, 28);
    record.writeUInt32LE(offset, 42);
    central.push(record, filename);
    offset += header.length + filename.length + compressed.length;
  }
  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...local, directory, end]).toString("base64");
}

const manifest = '\ufeff{"apiVersion":1,"id":"sample","name":"Sample"}';
const valid = zip([["bundle/extension.json", manifest], ["bundle/ERB/한글.ERB", "@MAIN\nRETURN\n"], ["bundle/README", "hello", 0]]);
const duplicates = zip([["extension.json", manifest], ["ERB/A.ERB", "a"], ["erb/a.erb", "b"]]);
const traversal = zip([["extension.json", manifest], ["../escape", "a"]]);
const conflict = zip([["extension.json", manifest], ["ERB", "a"], ["ERB/a.ERB", "b"]]);
const outside = zip([["bundle/extension.json", manifest], ["outside.txt", "a"]]);
const disabledInvalid = zip([["extension.json", '{"apiVersion":2,"id":"off","enabled":false}']]);
const disabled = zip([["extension.json", '{"apiVersion":1,"id":"off","enabled":false}']]);
const corrupted = Buffer.from(valid, "base64");
corrupted[30 + Buffer.byteLength("bundle/extension.json") + 2] ^= 0xff;
const script = await build({
  stdin: {
    contents: 'export { extensionLibrary, installExtensionZip, removeInstalledExtension, damagedExtensions, removeDamagedExtension } from "./web/runtime/extension-library.ts"; export { loadExtensionSelection } from "./web/runtime/extension.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "ExtensionLibraryTest",
  platform: "browser",
});
stop();
const server = createServer((_request, response) => response.end("<!doctype html><title>Extensions</title>"));
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.addScriptTag({ content: script.outputFiles[0].text });
  const result = await page.evaluate(async (fixtures) => {
    const api = ExtensionLibraryTest;
    const file = (base64) => new File([Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))], "extension.zip");
    const rejected = async (base64) => {
      try { await api.installExtensionZip(file(base64)); return false; } catch { return true; }
    };
    const clean = await api.extensionLibrary();
    const installed = await api.installExtensionZip(file(fixtures.valid));
    const snapshot = await api.extensionLibrary();
    const selected = await api.loadExtensionSelection(snapshot);
    const path = "sample/ERB/한글.ERB";
    const source = new TextDecoder().decode(await snapshot.readFile(path));
    const invalid = [];
    for (const candidate of [fixtures.duplicates, fixtures.traversal, fixtures.conflict, fixtures.outside, fixtures.disabledInvalid, fixtures.corrupted, fixtures.valid]) {
      invalid.push(await rejected(candidate));
    }
    await api.installExtensionZip(file(fixtures.disabled));
    await api.removeInstalledExtension("SAMPLE");
    const after = await api.extensionLibrary();

    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-extension-library");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    await new Promise((resolve, reject) => {
      const tx = db.transaction("packages", "readwrite");
      tx.objectStore("packages").put({ id: "broken", files: [{ path: "extension.json", data: new Blob(['{"apiVersion":9,"id":"broken"}']) }] }, "broken");
      tx.oncomplete = resolve;
      tx.onerror = () => reject(tx.error);
    });
    db.close();
    const mixed = await api.extensionLibrary();
    const browserDamage = api.damagedExtensions(mixed);
    const browserGood = (await mixed.list("")).map(entry => entry.path);
    await api.removeDamagedExtension(browserDamage[0]);

    const archives = new Map();
    window.__BRERA_DESKTOP__ = true;
    window.__BRERA_DESKTOP_NONCE__ = "session";
    window.breraDesktopListExtensions = async nonce => nonce === "session" ? [...archives.keys()].map(id => ({key: id, id})) : [];
    window.breraDesktopInstallExtension = async (id, data, nonce) => {
      if (nonce === "session") archives.set(id, data);
    };
    const reads = [];
    window.breraDesktopReadExtension = async (id, nonce) => {
      reads.push(id);
      return nonce === "session" ? archives.get(id) : "";
    };
    window.breraDesktopRemoveDamagedExtension = async () => {};
    window.breraDesktopRemoveExtension = async (id, nonce) => {
      if (nonce === "session") archives.delete(id);
    };
    await api.installExtensionZip(file(fixtures.valid));
    archives.set("broken", fixtures.corrupted);
    const native = await api.extensionLibrary();
    const damage = api.damagedExtensions(native);
    reads.length = 0;
    await api.extensionLibrary(["sample"]);
    const selectedReads = reads.slice();
    const refused = await api.extensionLibrary(["broken"]).then(() => false, error => /broken.*damaged/.test(error.message));
    await api.removeDamagedExtension(damage[0]);
    await api.removeInstalledExtension("SAMPLE");
    return {
      desktopSource: new TextDecoder().decode(await native.readFile(path)),
      desktopCount: archives.size,
      damaged: damage.map(item => item.id), selectedReads, refused,
      browserDamage: browserDamage.map(item => item.id), browserGood,
      clean: await clean.list(""),
      installed: installed.id,
      selected: selected.extensions.map((extension) => extension.manifest.id),
      source,
      invalid,
      old: new TextDecoder().decode(await snapshot.readFile(path)),
      after: (await after.list("")).map((entry) => entry.path),
      removed: await after.readFile(path),
    };
  }, { valid, duplicates, traversal, conflict, outside, disabledInvalid, disabled, corrupted: corrupted.toString("base64") });
  assert.deepEqual(result, {
    desktopSource: "@MAIN\nRETURN\n", desktopCount: 0, damaged: ["broken"], selectedReads: ["sample"], refused: true, browserDamage: ["broken"], browserGood: ["off"],
    clean: [], installed: "sample", selected: ["sample"], source: "@MAIN\nRETURN\n",
    invalid: [true, true, true, true, true, true, true], old: "@MAIN\nRETURN\n",
    after: ["off"], removed: null,
  });
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
console.log("extension library browser ok");
