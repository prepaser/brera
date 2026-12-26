import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { crc32 } from "node:zlib";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  entryPoints: ["web/runtime/extension-zip.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  write: false,
});
const { writeZipStream, openZip } = await import(`data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`);
const encoder = new TextEncoder();
async function legacyZip(name, unicode, checksum = crc32(name)) {
  const file = await writeZipStream(["x".repeat(name.length)], async () => encoder.encode("data"));
  const bytes = Buffer.from(await file.arrayBuffer());
  const end = bytes.subarray(-22);
  const central = end.readUInt32LE(16);
  bytes.writeUInt16LE(0, 6);
  bytes.writeUInt16LE(0, central + 8);
  name.copy(bytes, 30);
  name.copy(bytes, central + 46);
  if (!unicode) return new Blob([bytes]);
  const field = Buffer.alloc(9 + Buffer.byteLength(unicode));
  field.writeUInt16LE(0x7075);
  field.writeUInt16LE(field.length - 4, 2);
  field[4] = 1;
  field.writeUInt32LE(checksum, 5);
  field.write(unicode, 9);
  bytes.writeUInt16LE(field.length, central + 30);
  end.writeUInt32LE(end.readUInt32LE(12) + field.length, 12);
  return new Blob([bytes.subarray(0, -22), field, end]);
}
const korean = Buffer.from("c7d1b1db2e747874", "hex");
const japanese = Buffer.from("8365835883672e747874", "hex");
assert.equal((await openZip(await legacyZip(korean)))[0].path, "한글.txt");
assert.equal((await openZip(await legacyZip(japanese)))[0].path, "テスト.txt");
assert.equal((await openZip(await legacyZip(korean, "원본.txt")))[0].path, "원본.txt");
assert.equal((await openZip(await legacyZip(korean, "다른.txt", 0)))[0].path, "한글.txt");
await assert.rejects(openZip(await legacyZip(korean, "../escape")), /unsafe ZIP path/);
await assert.rejects(openZip(await legacyZip(korean), { utf8Only: true }), /UTF-8/);

const game = async message => {
  const sources = new Map([
    ["collection/game/ERB/MAIN.ERB", `@SYSTEM_TITLE\nPRINTL ${message}\nINPUT\nRETURN\n`],
    ["collection/game/CSV/GAMEBASE.CSV", "version,1\n"],
  ]);
  const zip = await writeZipStream([...sources.keys()], async path => encoder.encode(sources.get(path)));
  return Buffer.from(await zip.arrayBuffer());
};
const inputFile = (name, buffer) => ({ name, mimeType: "application/zip", buffer });
const html = await readFile(new URL("../brera.html", import.meta.url));
const server = createServer((_, response) => response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  page.on("dialog", dialog => dialog.accept());
  const upload = async (button, file) => {
    const selected = page.waitForEvent("filechooser");
    await page.locator(button).click();
    await (await selected).setFiles(file);
  };
  const download = async button => {
    const downloaded = page.waitForEvent("download");
    await page.locator(button).click();
    const stream = await (await downloaded).createReadStream();
    const chunks = [];
    for await (const chunk of stream) chunks.push(chunk);
    return Buffer.concat(chunks);
  };
  const start = async title => {
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status").textContent === "Waiting input");
    assert.ok((await page.locator("#console").innerText()).includes(title));
  };
  const saves = async () => {
    await page.locator("#open-settings").click();
    await page.locator("#manage-saves").click();
  };
  const slot = name => page.locator("#save-files").getByText(name, { exact: true });
  const save = (name, text) => ({ name, mimeType: "application/octet-stream", buffer: Buffer.from(text) });

  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const providerBundle = await build({
    stdin: { contents: 'export { ZipFileProvider, ZipPathConflict } from "./web/runtime/zip-provider.ts"; export { ProjectFileStore } from "./web/runtime/project-file.ts"; export { importSaves } from "./web/runtime/save-transfer.ts"; export { writeZipStream, readExtensionZip } from "./web/runtime/extension-zip.ts";', resolveDir: process.cwd(), loader: "ts" },
    bundle: true, format: "iife", globalName: "ZipProviderTest", platform: "browser", write: false,
  });
  await page.addScriptTag({ content: providerBundle.outputFiles[0].text });
  await page.evaluate(async () => {
    const bytes = new TextEncoder().encode("save");
    const expectConflict = async operation => {
      try { await operation; } catch (error) {
        if (error instanceof ZipProviderTest.ZipPathConflict) return;
        throw error;
      }
      throw new Error("Accepted a file/directory conflict");
    };
    for (const [first, second] of [["sav/log", "sav/log/slot.sav"], ["sav/log/slot.sav", "sav/log"]]) {
      const provider = new ZipProviderTest.ZipFileProvider(crypto.randomUUID(), [], "", "test");
      await provider.writeFile(first, bytes);
      await expectConflict(provider.writeFile(second, bytes));
      const saved = await provider.readFile(first);
      if (!saved || new TextDecoder().decode(saved) !== "save") throw new Error("existing save changed");
      await provider.deleteFile(first);
      await provider.writeFile(second, bytes);
    }
    const id = crypto.randomUUID();
    const archive = [{ path: "sav/log", size: bytes.length, read: async () => bytes }];
    const provider = new ZipProviderTest.ZipFileProvider(id, archive, "", "test");
    const external = await navigator.storage.getDirectory();
    const separate = new ZipProviderTest.ZipFileProvider(crypto.randomUUID(), archive, "", "test", external);
    if (await separate.checkFileTarget("sav/log") !== null) throw new Error("External folder bypassed the listing check");
    await expectConflict(separate.writeFile("sav/log/slot.sav", bytes));
    await separate.deleteFile("sav/log");
    await separate.writeFile("sav/log/slot.sav", bytes);
    await separate.validateTree();
    const db = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-zip-writes");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    await new Promise((resolve, reject) => {
      const tx = db.transaction("files", "readwrite");
      tx.objectStore("files").put({ path: "sav/log/slot.sav", data: new Blob(["child"]) }, [`zip:${id}`, "sav/log/slot.sav"]);
      tx.oncomplete = resolve;
      tx.onerror = () => reject(tx.error);
    });
    db.close();
    await expectConflict(provider.validateTree());
    const recovery = await provider.recoveryFiles();
    if (recovery.length !== 2 || new TextDecoder().decode(await recovery[1].read()) !== "child") throw new Error("conflicting saves unavailable for recovery");
  });
  await page.evaluate(async () => {
    const bytes = new TextEncoder().encode("data");
    const paths = Array.from({ length: 40 }, (_, i) => `sav/slot${39 - i}.sav`);
    const blob = await ZipProviderTest.writeZipStream(paths, async () => bytes);
    const countReads = file => {
      const slice = file.slice.bind(file);
      let count = 0;
      file.slice = (...args) => { count++; return slice(...args); };
      return () => count;
    };
    const extension = new File([blob], "extension.zip");
    const extensionReads = countReads(extension);
    const files = await ZipProviderTest.readExtensionZip(extension);
    if (files.map(file => file.path).join() !== paths.join()) throw new Error("Extension ZIP order changed");
    if (extensionReads() > 3) throw new Error(`Extension ZIP read ${extensionReads()} ranges`);
    const saved = [];
    let confirmed;
    const store = {
      prepareWrite: async path => ({ path, primary: { data: bytes } }),
      writePreparedFile: async (data, prepared) => {
        if (new TextDecoder().decode(data) !== "data") throw new Error("Save contents changed");
        saved.push(prepared.path);
        return true;
      },
    };
    const backup = new File([blob], "backup.zip");
    const saveReads = countReads(backup);
    await ZipProviderTest.importSaves(store, backup, {
      useSaveFolder: true,
      confirmOverwrite: async conflicts => { confirmed = [...conflicts]; return true; },
    });
    if (saved.join() !== paths.join() || confirmed.join() !== paths.join()) throw new Error("Save import order changed");
    if (saveReads() > 3) throw new Error(`Save ZIP read ${saveReads()} ranges`);
  });
  await page.evaluate(async () => {
    const bytes = new TextEncoder().encode("save");
    const provider = new ZipProviderTest.ZipFileProvider(crypto.randomUUID(), [
      { path: "sav/a/original.sav", size: bytes.length, read: async () => bytes },
      { path: "sav/a/deleted.sav", size: bytes.length, read: async () => bytes },
    ], "", "test");
    await provider.deleteFile("sav/a/deleted.sav");
    await provider.writeFile("sav/a/added.sav", bytes);
    await provider.writeFile("sav/a/￿.sav", bytes);
    await provider.writeFile("sav/ab/neighbor.sav", bytes);
    const getAll = IDBObjectStore.prototype.getAll;
    let count = -1;
    IDBObjectStore.prototype.getAll = function (...args) {
      const result = getAll.apply(this, args);
      if (this.name === "files") result.addEventListener("success", () => { count = result.result.length; });
      return result;
    };
    try {
      const listed = await provider.list("SAV/A");
      if (listed.map(item => item.path).join() !== "sav/a/added.sav,sav/a/original.sav,sav/a/￿.sav") throw new Error("ZIP directory listing changed");
      if (count !== 3) throw new Error(`ZIP directory query returned ${count} records`);
      await provider.writeFile("sav/a/later.sav", bytes);
      if (!(await provider.list("sav/a")).some(item => item.path === "sav/a/later.sav")) throw new Error("ZIP directory listing became stale");
    } finally {
      IDBObjectStore.prototype.getAll = getAll;
    }
    const root = await navigator.storage.getDirectory();
    const folder = crypto.randomUUID();
    const directory = await root.getDirectoryHandle(folder, { create: true });
    try {
      const sav = await directory.getDirectoryHandle("sav", { create: true });
      const a = await sav.getDirectoryHandle("a", { create: true });
      const file = await a.getFileHandle("external.sav", { create: true });
      const writable = await file.createWritable();
      await writable.write(bytes);
      await writable.close();
      const external = new ZipProviderTest.ZipFileProvider(provider.identity.slice(4), [], "", "test", directory);
      const names = (await external.list("sav/a")).map(item => item.path);
      if (!names.includes("sav/a/added.sav") || !names.includes("sav/a/external.sav")) throw new Error("ZIP listing missed the external save folder");
    } finally {
      await root.removeEntry(folder, { recursive: true });
    }
  });
  await page.evaluate(async () => {
    const bytes = new TextEncoder().encode("new");
    const id = crypto.randomUUID();
    const archive = [
      { path: "resources/first/image.png", size: 1, read: async () => Uint8Array.of(1) },
      ...["sav/σ.sav", "sav/ς.sav", "sav/deleted"].map(path => ({ path, size: bytes.length, read: async () => bytes })),
    ];
    const provider = new ZipProviderTest.ZipFileProvider(id, archive, "", "test");
    const other = new ZipProviderTest.ZipFileProvider(id, archive, "", "test");
    const store = new ZipProviderTest.ProjectFileStore(provider, () => true);
    if (await provider.checkFileTarget("sav/Σ.sav") !== null) throw new Error("Case ambiguity bypassed the listing check");
    try {
      await store.assertFileTarget("sav/Σ.sav");
      throw new Error("Accepted ambiguous file names");
    } catch (error) {
      if (!String(error).includes("has ambiguous case-insensitive matches")) throw error;
    }
    await other.deleteFile("sav/deleted");
    await store.assertFileTarget("sav/deleted/child.sav");
    await other.writeFile("sav/parent", bytes);
    try {
      await store.assertFileTarget("sav/parent/child.sav");
      throw new Error("Accepted a file as a directory");
    } catch (error) {
      if (error.name !== "TypeMismatchError") throw error;
    }
    await store.writeFile("resources/first/temporary.png", bytes);
    const getAll = IDBObjectStore.prototype.getAll;
    let listings = 0;
    IDBObjectStore.prototype.getAll = function (...args) {
      if (this.name === "files") listings++;
      return getAll.apply(this, args);
    };
    try {
      const first = await store.listFiles("resources", true, undefined, undefined, true);
      if (first.paths.join() !== "resources/first/image.png,resources/first/temporary.png") throw new Error("Inventory lost an entry");
      if (listings !== 2) throw new Error(`Inventory read ${listings} listings`);
      await other.writeFile("resources/second/image.png", bytes);
      const second = await store.listFiles("resources", true, undefined, undefined, true);
      if (!second.paths.includes("resources/second/image.png")) throw new Error("Inventory reused a stale listing");
    } finally {
      IDBObjectStore.prototype.getAll = getAll;
    }

    const names = ["sav/first.sav", "sav/second.sav"];
    const blob = await ZipProviderTest.writeZipStream(names, async () => bytes);
    const originalWrite = store.writePreparedFile.bind(store);
    store.writePreparedFile = async (...args) => {
      const result = await originalWrite(...args);
      if (args[1].path === names[0]) await other.writeFile("sav/second.sav/extra.dat", bytes);
      return result;
    };
    try {
      await ZipProviderTest.importSaves(store, new File([blob], "backup.zip"), { useSaveFolder: true });
      throw new Error("Import hid a directory created during the operation");
    } catch (error) {
      if (!String(error).includes("stopped after 1 of 2")) throw error;
    }
    if (!(await other.readFile("sav/second.sav/extra.dat"))) throw new Error("Import lost the external change");
    if (!(await store.readFile("sav/first.sav"))) throw new Error("Import lost the completed file");
    const cancelled = new AbortController();
    cancelled.abort();
    try {
      await store.assertFileTarget("sav/new.sav", cancelled.signal);
      throw new Error("Accepted a cancelled check");
    } catch (error) {
      if (error.name !== "AbortError") throw error;
    }
  });
  await page.locator("#select-zip").click();
  const first = await game("READY");
  await upload("#zip-add", inputFile("game.zip", first));
  await start("READY");
  await page.locator("#quick-save").click();
  await saves();
  await upload("#save-import-button", save("save01.sav", "persistent"));
  await slot("save01.sav").waitFor();
  const conflictFiles = new Map([["log", "parent"], ["sav/log/slot.sav", "child"]]);
  const conflict = await writeZipStream([...conflictFiles.keys()], async path => encoder.encode(conflictFiles.get(path)));
  await upload("#save-import-button", inputFile("conflict.zip", Buffer.from(await conflict.arrayBuffer())));
  await page.waitForFunction(() => document.querySelector("#save-manager [role=status]")?.textContent?.includes("directory"));
  assert.equal(await slot("sav/log/slot.sav").count(), 0);
  assert.equal(await slot("sav/log").count(), 0);
  const quick = await download("#quick-export");
  assert.ok(quick.length > 0);
  await page.locator("#save-close").click();
  await page.locator("#setting-memory-only-writes").check();
  await page.locator("#manage-saves").click();
  await upload("#save-import-button", save("save02.sav", "temporary"));
  await slot("save02.sav").waitFor();
  const backup = await download("#save-export-all");
  const entries = await openZip(new Blob([backup]));
  assert.deepEqual(entries.map(entry => entry.path), ["save01.sav", "save02.sav"]);
  assert.deepEqual(await Promise.all(entries.map(async entry => new TextDecoder().decode(await entry.read()))), ["persistent", "temporary"]);

  await page.reload();
  await page.locator("#select-zip").click();
  await upload("#zip-add", inputFile("renamed.zip", first));
  await page.waitForFunction(() => !document.querySelector("#start-project").disabled);
  await page.locator("#select-zip").click();
  const second = inputFile("version2.zip", await game("UPDATED"));
  await upload("#zip-add", second);
  await page.locator("#zip-library").waitFor({ state: "hidden" });
  await page.locator("#select-zip").click();
  const separate = page.locator(".zip-game").filter({ hasText: "version2.zip" });
  await separate.locator('[data-action="remove"]').click();
  await separate.waitFor({ state: "detached" });
  await upload('#zip-games [data-action="update"]', second);
  await page.locator("#zip-library").waitFor({ state: "hidden" });
  await page.locator("#select-zip").click();
  await separate.locator('[data-action="remove"]').click();
  await separate.waitFor({ state: "detached" });
  await upload("#zip-add", second);
  await page.locator("#zip-library").waitFor({ state: "hidden" });
  await start("UPDATED");
  await saves();
  await slot("save01.sav").waitFor();
  assert.equal(await slot("save02.sav").count(), 0);
  const damaged = await writeZipStream(["save01.sav", "save02.sav"], async path => encoder.encode("replacement-" + path));
  const corrupt = Buffer.from(await damaged.arrayBuffer());
  corrupt[corrupt.indexOf("replacement-save02.sav")] ^= 1;
  await upload("#save-import-button", inputFile("damaged.zip", corrupt));
  await page.locator("#save-manager").getByText(/Corrupt ZIP entry/).waitFor();
  assert.equal((await download("#save-files button:last-child")).toString(), "persistent");

  await upload("#save-import-button", inputFile("saves.zip", backup));
  await slot("save02.sav").waitFor();
  assert.equal((await download("#save-files button:last-child")).toString(), "temporary");
  await page.locator("#save-close").click();
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}

console.log("zip project browser ok");
