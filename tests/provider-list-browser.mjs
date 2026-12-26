import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";
import { installWebDavRoute } from "./lib/era-provider-harness.mjs";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { encode } from "@msgpack/msgpack";

const bundle = await build({
  stdin: {
    contents: `
      import { HttpFileProvider, WebDavFileProvider, LocalFileProvider, ScopedFileProvider } from ${JSON.stringify("./web/runtime/provider.ts")};
      import { ProjectFileStore } from ${JSON.stringify("./web/runtime/project-file.ts")};
      import { sourceTarget } from ${JSON.stringify("./web/runtime/source-persistence.ts")};
      import { scanProviderBundle } from ${JSON.stringify("./web/runtime/project-scan.ts")};
      export { LocalSourceCache } from "./web/runtime/local-source-cache.ts";
      export { captureProjectRevision, providerResourceInventory } from "./web/runtime/provider-internals.ts";
      export { HttpFileProvider, WebDavFileProvider, LocalFileProvider, ScopedFileProvider, ProjectFileStore, sourceTarget, scanProviderBundle };
    `,
    resolveDir: process.cwd(),
    sourcefile: "provider-list-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraProviderListTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.route("https://provider.test/**", (route) =>
    route.fulfill({ status: 200, contentType: "text/html", body: "<!doctype html><title>provider list test</title>" }));
  await page.goto("https://provider.test/");
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const project = await mkdtemp(join(tmpdir(), "brera-dav-scan-"));
  try {
    await mkdir(join(project, "ERB"));
    await writeFile(join(project, "ERB", "MAIN.ERB"), "@SYSTEM_TITLE\nPRINTL OLD\nRETURN\n");
    await writeFile(join(project, ".brera-project.json"), JSON.stringify({ version: 1, files: ["ERB/MAIN.ERB"] }));
    await writeFile(join(project, ".brera-project.msgpack"), encode({ version: 1, files: [{ path: "ERB/MAIN.ERB", data: new TextEncoder().encode("@SYSTEM_TITLE\nPRINTL PACK\nRETURN\n") }] }));
    const dav = await installWebDavRoute(page, { projectPath: project, overlay: "memory" });
    try {
      const edit = await page.evaluate(async (url) => {
        const { WebDavFileProvider, scanProviderBundle } = BreraProviderListTest;
        const first = new WebDavFileProvider(url);
        const initial = await scanProviderBundle(first);
        await first.writeFile("ERB/MAIN.ERB", new TextEncoder().encode("@SYSTEM_TITLE\nPRINTL NEW\nRETURN\n"));
        const next = await scanProviderBundle(new WebDavFileProvider(url));
        return [initial.sources[0].text, next.sources[0].text];
      }, dav.url);
      assert.match(edit[0], /OLD/);
      assert.match(edit[1], /NEW/);
    } finally { await dav.dispose(); }
  } finally { await rm(project, { recursive: true, force: true }); }
  const result = await page.evaluate(async () => {
    const calls = [];
    let deleteHeaders = null;
    globalThis.fetch = async (input, init = {}) => {
      const url = new URL(String(input));
      const method = init.method ?? "GET";
      calls.push(`${method} ${url.pathname}`);
      if (url.origin === "https://http.test" && method === "GET") {
        return new Response(
          '<a href="http://[">bad</a><a href="MAIN.ERB">upper</a><a href="main.erb">lower</a>',
          { status: 200, headers: { "content-type": "text/html" } },
        );
      }
      if (url.origin === "https://dav.test" && method === "PROPFIND") {
        const body = url.pathname.endsWith("/game/")
          ? `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
              <d:response><d:href>http://[</d:href></d:response>
              <d:response><d:href>/game/ERB/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
              <d:response><d:href>/game/erb/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            </d:multistatus>`
          : `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
              <d:response><d:href>http://[</d:href></d:response>
              <d:response><d:href>/game/ERB/MAIN.ERB</d:href><d:propstat><d:prop><d:getetag>"good"</d:getetag></d:prop></d:propstat></d:response>
            </d:multistatus>`;
        return new Response(body, { status: 207, headers: { "content-type": "application/xml" } });
      }
      if (url.origin === "https://dav.test" && method === "HEAD") {
        return new Response(null, { status: 405 });
      }
      if (url.origin === "https://dav.test" && method === "GET") {
        return new Response(new Uint8Array([1]), { status: 200 });
      }
      if (url.origin === "https://dav.test" && method === "DELETE") {
        deleteHeaders = init.headers;
        return new Response(null, { status: 204 });
      }
      throw new Error(`unexpected request: ${method} ${url.href}`);
    };

    const http = new BreraProviderListTest.HttpFileProvider("https://http.test/game/");
    const dav = new BreraProviderListTest.WebDavFileProvider(
      "https://dav.test/game/",
      "webdav-list-test",
    );
    const httpEntries = await http.list("");
    const davEntries = await dav.list("");
    await dav.deleteFile("ERB/MAIN.ERB");
    return { httpEntries, davEntries, deleteHeaders, calls };
  });
  assert.deepEqual(result.httpEntries.map((entry) => entry.path).sort(), ["MAIN.ERB", "main.erb"]);
  assert.deepEqual(result.davEntries.map((entry) => entry.path).sort(), ["ERB", "erb"]);
  assert.equal(result.deleteHeaders["If-Match"], '"good"');

  const encodedNames = await page.evaluate(async () => {
    globalThis.fetch = async (input, init = {}) => {
      const url = new URL(String(input));
      const invalid = url.hostname.startsWith("invalid-");
      const scoped = url.hostname.startsWith("scoped-");
      const hrefs = ["x%25FF.ERB", "x%255C.ERB", "malformed%QZ.ERB", "notes%FF.txt", "sub/hidden%FF.ERB", "sub%2Fhidden%FF.ERB", "https://outside.test/%FF", ...(invalid ? ["x%FF.ERB", "x%FE%2EERB"] : [])];
      if (init.method === "PROPFIND") {
        const responses = hrefs.map((href) => `<d:response><d:href>${scoped && !href.startsWith("https:") ? `/game/mod/${href}` : href}</d:href></d:response>`).join("");
        return new Response(`<d:multistatus xmlns:d="DAV:">${responses}</d:multistatus>`, { status: 207 });
      }
      return new Response(hrefs.map((href) => `<a href="${href}">file</a>`).join(""), { status: 200 });
    };
    async function list(provider) {
      try {
        const entries = await provider.list("");
        return { paths: entries.map((entry) => entry.path), invalid: entries.filter((entry) => entry.invalidUtf8).map((entry) => entry.path) };
      } catch (error) {
        return { error: String(error) };
      }
    }
    return {
      http: await list(new BreraProviderListTest.HttpFileProvider("https://valid-http.test/game/")),
      dav: await list(new BreraProviderListTest.WebDavFileProvider("https://valid-dav.test/game/")),
      scopedHttp: await list(new BreraProviderListTest.ScopedFileProvider(new BreraProviderListTest.HttpFileProvider("https://scoped-http.test/game/"), "mod")),
      scopedDav: await list(new BreraProviderListTest.ScopedFileProvider(new BreraProviderListTest.WebDavFileProvider("https://scoped-dav.test/game/"), "mod")),
      invalidHttp: await list(new BreraProviderListTest.HttpFileProvider("https://invalid-http.test/game/")),
      invalidDav: await list(new BreraProviderListTest.WebDavFileProvider("https://invalid-dav.test/game/")),
    };
  });
  assert.deepEqual(encodedNames.http.paths, ["x%5C.ERB", "x%FF.ERB"]);
  assert.deepEqual(encodedNames.dav.paths, ["x%5C.ERB", "x%FF.ERB"]);
  assert.deepEqual(encodedNames.scopedHttp.paths, ["x%5C.ERB", "x%FF.ERB"]);
  assert.deepEqual(encodedNames.scopedDav.paths, ["x%5C.ERB", "x%FF.ERB"]);
  assert.deepEqual(encodedNames.invalidHttp.invalid.sort(), ["x%FE.ERB", "x%FF.ERB"]);
  assert.deepEqual(encodedNames.invalidDav.invalid.sort(), ["x%FE.ERB", "x%FF.ERB"]);

  const unsupportedSources = await page.evaluate(async () => {
    globalThis.fetch = async (input, init = {}) => {
      const url = new URL(String(input));
      const scoped = url.hostname.startsWith("scoped-");
      const dav = url.hostname.includes("-dav");
      const prefix = scoped ? "/game/mod/" : "/game/";
      const hrefs = ["MAIN.ERB", "ERB%5CROOT.ERB", "unrelated%5Cname.txt"];
      if (init.method === "PROPFIND") {
        const responses = hrefs.map((href) => `<d:response><d:href>${prefix}${href}</d:href></d:response>`).join("");
        return new Response(`<d:multistatus xmlns:d="DAV:">${responses}</d:multistatus>`, { status: 207 });
      }
      if (url.pathname.endsWith(".brera-project.msgpack") || url.pathname.endsWith(".brera-project.json")) {
        return new Response(null, { status: 404 });
      }
      if (url.pathname.endsWith("/MAIN.ERB")) return new Response("@SYSTEM_TITLE\nRETURN\n");
      if (url.pathname === prefix || (!scoped && url.pathname === "/game/")) {
        return new Response(hrefs.map((href) => `<a href="${href}">file</a>`).join(""));
      }
      throw new Error(`unexpected request for ${dav ? "WebDAV" : "HTTP"}: ${url.href}`);
    };
    const test = async (dav, scoped) => {
      const hostname = `${scoped ? "scoped" : "root"}-${dav ? "dav" : "http"}.test`;
      let provider = dav
        ? new BreraProviderListTest.WebDavFileProvider(`https://${hostname}/game/`)
        : new BreraProviderListTest.HttpFileProvider(`https://${hostname}/game/`);
      if (scoped) provider = new BreraProviderListTest.ScopedFileProvider(provider, "mod");
      const entries = await provider.list("");
      try {
        await BreraProviderListTest.scanProviderBundle(provider);
        return { paths: entries.map(({ path }) => path), error: null };
      } catch (error) {
        return { paths: entries.map(({ path }) => path), error: String(error) };
      }
    };
    return Promise.all([test(false, false), test(true, false), test(false, true), test(true, true)]);
  });
  for (const result of unsupportedSources) {
    assert.ok(result.paths.includes("ERB\\ROOT.ERB"));
    assert.ok(!result.paths.some((path) => path.includes("unrelated")));
    assert.match(result.error, /filename contains a backslash.*Rename/);
  }

  const unsupportedDirectories = await page.evaluate(async () => {
    globalThis.fetch = async (input, init = {}) => {
      const url = new URL(String(input));
      const scoped = url.hostname.startsWith("scoped-");
      const standard = url.hostname.includes("-standard-");
      const recursive = !url.hostname.includes("-nonrecursive-");
      const prefix = scoped ? "/game/mod/" : "/game/";
      const withinErb = url.pathname === `${prefix}ERB/`;
      const entries = withinErb
        ? [{ name: "MAIN.ERB", directory: false }]
        : [
          { name: standard ? "ERB/" : "MAIN.ERB", directory: standard },
          { name: "emuera.config", directory: false },
          { name: "EXTRA%5CSTUFF/", directory: true },
          { name: "unrelated%5Cname.txt", directory: false },
        ];
      if (init.method === "PROPFIND") {
        const responses = entries.map(({ name, directory }) =>
          `<d:response><d:href>${withinErb ? `${prefix}ERB/` : prefix}${name}</d:href>${directory ? "<d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat>" : ""}</d:response>`).join("");
        return new Response(`<d:multistatus xmlns:d="DAV:">${responses}</d:multistatus>`, { status: 207 });
      }
      if (url.pathname.endsWith(".brera-project.msgpack") || url.pathname.endsWith(".brera-project.json")) {
        return new Response(null, { status: 404 });
      }
      if (url.pathname.endsWith("/MAIN.ERB")) return new Response("@SYSTEM_TITLE\nRETURN\n");
      if (url.pathname.endsWith("/emuera.config")) return new Response(`SearchSubdirectory:${recursive ? "YES" : "NO"}\n`);
      if (url.pathname === prefix || withinErb) {
        return new Response(entries.map(({ name }) => `<a href="${name}">file</a>`).join(""));
      }
      throw new Error(`unexpected request: ${url.href}`);
    };
    const test = async (dav, scoped, mode) => {
      const hostname = `${scoped ? "scoped" : "root"}-${mode}-${dav ? "dav" : "http"}.test`;
      let provider = dav
        ? new BreraProviderListTest.WebDavFileProvider(`https://${hostname}/game/`)
        : new BreraProviderListTest.HttpFileProvider(`https://${hostname}/game/`);
      if (scoped) provider = new BreraProviderListTest.ScopedFileProvider(provider, "mod");
      const entries = await provider.list("");
      try {
        const bundle = await BreraProviderListTest.scanProviderBundle(provider);
        return { mode, paths: entries.map(({ path }) => path), sources: bundle.sources.map(({ path }) => path) };
      } catch (error) {
        return { mode, paths: entries.map(({ path }) => path), error: String(error) };
      }
    };
    return Promise.all([false, true].flatMap((dav) =>
      [false, true].flatMap((scoped) =>
        ["recursive", "nonrecursive", "standard"].map((mode) => test(dav, scoped, mode)))));
  });
  for (const result of unsupportedDirectories) {
    assert.ok(result.paths.includes("EXTRA\\STUFF"));
    assert.ok(!result.paths.some((path) => path.includes("unrelated")));
    if (result.mode === "recursive") {
      assert.match(result.error, /directory name contains a backslash.*Rename/);
    } else {
      assert.deepEqual(result.sources, [result.mode === "standard" ? "ERB/MAIN.ERB" : "MAIN.ERB"]);
    }
  }

  const cache = await page.evaluate(async () => {
    const { LocalSourceCache, LocalFileProvider, captureProjectRevision, scanProviderBundle } = BreraProviderListTest;
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("cache", { create: true });
    const write = async (name, text) => {
      const file = await dir.getFileHandle(name, { create: true });
      const stream = await file.createWritable();
      await stream.write(text);
      await stream.close();
    };
    const reads = [];
    const original = Blob.prototype.arrayBuffer;
    Blob.prototype.arrayBuffer = function () {
      reads.push(this.name);
      return original.call(this);
    };
    try {
      const launch = async () => {
        const provider = new LocalFileProvider(await root.getDirectoryHandle("cache"));
        const localSources = new LocalSourceCache(new AbortController().signal);
        const bundle = await scanProviderBundle(provider, { localSources });
        await captureProjectRevision(provider, bundle.sources.map(source => source.path), { localSources });
        await localSources.save();
        return [bundle.sources.map(source => source.text).join(","), reads.splice(0).length];
      };
      await write("MAIN.ERB", "@ONE");
      const cold = await launch();
      const warm = await launch();
      await write("MAIN.ERB", "@CHANGED");
      const edited = await launch();
      await write("PART.ERB", "@PART");
      const cancel = new AbortController();
      const partial = new LocalFileProvider(dir).createScanBatch({ localSources: new LocalSourceCache(cancel.signal) });
      await partial.readFile("PART.ERB", cancel.signal);
      cancel.abort();
      const firstReads = reads.splice(0);
      const resumed = await launch();
      await dir.removeEntry("PART.ERB");
      await LocalSourceCache.clear();
      return [cold, warm, edited, firstReads, resumed, await launch()];
    } finally {
      Blob.prototype.arrayBuffer = original;
    }
  });
  assert.deepEqual(cache, [["@ONE", 1], ["@ONE", 0], ["@CHANGED", 1], ["PART.ERB"], ["@CHANGED,@PART", 0], ["@CHANGED", 1]]);

  const digestReuse = await page.evaluate(async () => {
    const { LocalSourceCache, LocalFileProvider } = BreraProviderListTest;
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("digest-reuse", { create: true });
    const file = await dir.getFileHandle("MAIN.ERB", { create: true });
    const write = async (text) => {
      const output = await file.createWritable();
      await output.write(text);
      await output.close();
    };
    const digest = crypto.subtle.digest.bind(crypto.subtle);
    let calls = 0;
    crypto.subtle.digest = (...args) => { calls++; return digest(...args); };
    try {
      await write("@FIRST");
      const localSources = new LocalSourceCache(new AbortController().signal);
      const provider = new LocalFileProvider(dir);
      const scan = provider.createScanBatch({ localSources });
      const first = await scan.readFileWithReceipt("MAIN.ERB");
      const verify = provider.createScanBatch({ localSources, verifyOnly: true });
      const second = await verify.readFileWithReceipt("MAIN.ERB");
      await write("@CHANGED");
      const changed = await verify.readFileWithReceipt("MAIN.ERB");
      await localSources.save();
      return { calls, same: first.digest === second.digest, changed: first.digest !== changed.digest };
    } finally {
      crypto.subtle.digest = digest;
      await LocalSourceCache.clear();
    }
  });
  assert.deepEqual(digestReuse, { calls: 2, same: true, changed: true });

  const unretained = await page.evaluate(async () => {
    const { LocalSourceCache, LocalFileProvider } = BreraProviderListTest;
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("digest-unretained", { create: true });
    const file = await dir.getFileHandle("UNCACHED.ERB", { create: true });
    const localSources = new LocalSourceCache(new AbortController().signal);
    const provider = new LocalFileProvider(dir);
    const cache = await localSources.folder(provider.identity);
    const retained = new Uint8Array(8 * 1024 * 1024);
    for (let i = 0; i < 8; i++) cache.remember(`small${i}.erb`, { size: retained.length, lastModified: 1 }, retained);
    const data = new Uint8Array(9 * 1024 * 1024);
    const write = async () => {
      const output = await file.createWritable();
      await output.write(data);
      await output.close();
    };
    const original = FileSystemFileHandle.prototype.getFile;
    FileSystemFileHandle.prototype.getFile = async function (...args) {
      const current = await original.apply(this, args);
      return this.name === "UNCACHED.ERB" ? new File([current], current.name, { lastModified: 1 }) : current;
    };
    try {
      await write();
      const scan = provider.createScanBatch({ localSources });
      const first = await scan.readFileWithReceipt("UNCACHED.ERB");
      data[data.length - 1] = 1;
      await write();
      const verify = provider.createScanBatch({ localSources, verifyOnly: true });
      const second = await verify.readFileWithReceipt("UNCACHED.ERB");
      return first.digest !== second.digest;
    } finally {
      FileSystemFileHandle.prototype.getFile = original;
      await LocalSourceCache.clear();
    }
  });
  assert.equal(unretained, true);

  const selection = await page.evaluate(async () => {
    const { LocalSourceCache, LocalFileProvider } = BreraProviderListTest;
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("budget", { create: true });
    const provider = new LocalFileProvider(dir);
    const large = new Uint8Array(8 * 1024 * 1024);
    const small = new Uint8Array(1024 * 1024);
    const names = [...Array.from({ length: 8 }, (_, i) => `large${i}.erb`), ...Array.from({ length: 8 }, (_, i) => `small${i}.erb`)];
    const puts = [];
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, ...args) {
      if (this.transaction.db.name === "brera-local-sources" && value instanceof Map) puts.push([...value.keys()].sort());
      return put.call(this, value, ...args);
    };
    try {
      const scan = async (paths) => {
        const cache = new LocalSourceCache(new AbortController().signal);
        const folder = await cache.folder(provider.identity);
        for (const path of paths) {
          const data = path.startsWith("large") ? large : small;
          const file = { lastModified: 1, size: data.length };
          if (!folder.lookup(path, file)) folder.remember(path, file, data);
        }
        await cache.save();
      };
      await scan(names);
      const first = puts.splice(0);
      await scan([...names].reverse());
      const second = puts.splice(0);
      await scan(names.filter(path => path !== "small0.erb"));
      return { first, second, removed: puts.splice(0) };
    } finally {
      IDBObjectStore.prototype.put = put;
      await LocalSourceCache.clear();
    }
  });
  assert.equal(selection.first.length, 1);
  assert.equal(selection.first[0].length, 15);
  assert.ok(!selection.first[0].includes("large7.erb"));
  assert.deepEqual(selection.second, []);
  assert.equal(selection.removed.length, 1);
  assert.ok(!selection.removed[0].includes("small0.erb"));

  const resources = await page.evaluate(async () => {
    const { LocalFileProvider, ScopedFileProvider, providerResourceInventory } = BreraProviderListTest;
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle("resource-batch", { create: true });
    let folder = await dir.getDirectoryHandle("resources", { create: true });
    const write = async (name, value) => {
      const handle = await folder.getFileHandle(name, { create: true });
      const stream = await handle.createWritable();
      await stream.write(value);
      await stream.close();
    };
    await write("a.png", "old");
    await write("b.png", "second");
    const getHandle = FileSystemDirectoryHandle.prototype.getFileHandle;
    const getFile = FileSystemFileHandle.prototype.getFile;
    let lookups = 0;
    let replace = "";
    FileSystemDirectoryHandle.prototype.getFileHandle = function (...args) {
      lookups++;
      return getHandle.apply(this, args);
    };
    FileSystemFileHandle.prototype.getFile = async function (...args) {
      if (replace && this.name === "a.png") {
        const mode = replace;
        replace = "";
        if (mode === "directory") {
          await dir.removeEntry("resources", { recursive: true });
          folder = await dir.getDirectoryHandle("resources", { create: true });
        } else {
          await folder.removeEntry("a.png");
        }
        await write("a.png", mode);
      }
      return getFile.apply(this, args);
    };
    try {
      const provider = new LocalFileProvider(dir);
      const old = await providerResourceInventory(provider);
      const firstLookups = lookups;
      lookups = 0;
      const scoped = new ScopedFileProvider(new LocalFileProvider(root), "resource-batch");
      const scopedInventory = await providerResourceInventory(scoped);
      const scopedLookups = lookups;
      replace = "file";
      const changed = await providerResourceInventory(provider);
      const direct = await providerResourceInventory(provider);
      await folder.removeEntry("b.png");
      const beforeMoved = await providerResourceInventory(provider);
      replace = "directory";
      const moved = await providerResourceInventory(provider);
      const movedDirect = await providerResourceInventory(provider);
      return { firstLookups, scopedLookups, scoped: scopedInventory.revision, old: old.revision, changed: changed.revision, direct: direct.revision, beforeMoved: beforeMoved.revision, moved: moved.revision, movedDirect: movedDirect.revision };
    } finally {
      FileSystemDirectoryHandle.prototype.getFileHandle = getHandle;
      FileSystemFileHandle.prototype.getFile = getFile;
    }
  });
  assert.equal(resources.firstLookups, 0);
  assert.equal(resources.scopedLookups, 0);
  assert.equal(resources.scoped, resources.old);
  assert.notEqual(resources.old, resources.changed);
  assert.equal(resources.changed, resources.direct);
  assert.notEqual(resources.moved, resources.beforeMoved);
  assert.equal(resources.moved, resources.movedDirect);

  const local = await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const name = `provider-overlap-${crypto.randomUUID()}`;
    const parent = await root.getDirectoryHandle(name, { create: true });
    const child = await parent.getDirectoryHandle("child", { create: true });
    const file = await child.getFileHandle("MAIN.ERB", { create: true });
    const initial = await file.createWritable();
    await initial.write("old");
    await initial.close();
    const scoped = new BreraProviderListTest.ScopedFileProvider(
      new BreraProviderListTest.LocalFileProvider(parent), "child",
    );
    const direct = new BreraProviderListTest.LocalFileProvider(child);
    const first = BreraProviderListTest.sourceTarget(scoped, { path: "MAIN.ERB", text: "old" }, "scoped");
    const second = BreraProviderListTest.sourceTarget(direct, { path: "MAIN.ERB", text: "old" }, "direct");
    const original = FileSystemFileHandle.prototype.createWritable;
    let enter;
    let release;
    const entered = new Promise((resolve) => { enter = resolve; });
    const released = new Promise((resolve) => { release = resolve; });
    let closes = 0;
    let firstWrite;
    let secondWrite;
    FileSystemFileHandle.prototype.createWritable = async function (...args) {
      const writable = await original.apply(this, args);
      const close = writable.close.bind(writable);
      writable.close = async () => {
        closes += 1;
        if (closes === 1) { enter(); await released; }
        await close();
      };
      return writable;
    };
    try {
      firstWrite = first.write("one");
      await entered;
      secondWrite = second.write("two");
      const deadline = performance.now() + 5000;
      let contended = false;
      while (performance.now() < deadline) {
        const locks = await navigator.locks.query();
        if (locks.pending.some((pending) => pending.name.startsWith("brera-local-write:") &&
          locks.held.some((held) => held.name === pending.name))) { contended = true; break; }
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      if (!contended) throw new Error("overlapping roots did not contend for the same write lock");
      release();
      const writes = await Promise.allSettled([firstWrite, secondWrite]);
      const text = await (await file.getFile()).text();
      FileSystemFileHandle.prototype.createWritable = original;
      const sigmaFile = await child.getFileHandle("Σ.txt", { create: true });
      const sigmaInitial = await sigmaFile.createWritable();
      await sigmaInitial.write("old sigma");
      await sigmaInitial.close();
      const store = new BreraProviderListTest.ProjectFileStore(direct, () => false);
      const before = new TextDecoder().decode(await store.readFile("ς.txt"));
      await store.writeFile("ς.txt", new TextEncoder().encode("new sigma"));
      const alias = await (await sigmaFile.getFile()).text();
      const distinct = await child.getFileHandle("ς.txt", { create: true });
      const distinctWriter = await distinct.createWritable();
      await distinctWriter.write("distinct");
      await distinctWriter.close();
      await store.writeFile("Σ.txt", new TextEncoder().encode("exact"));
      let ambiguous = false;
      try { await store.readFile("σ.txt"); } catch (error) { ambiguous = /ambiguous case-insensitive matches/.test(String(error)); }
      return {
        writes: writes.map((result) => result.status),
        text,
        closes,
        before,
        alias,
        distinct: await (await distinct.getFile()).text(),
        ambiguous,
      };
    } finally {
      release();
      await Promise.allSettled([firstWrite, secondWrite].filter(Boolean));
      FileSystemFileHandle.prototype.createWritable = original;
      await root.removeEntry(name, { recursive: true });
    }
  });
  assert.deepEqual(local, {
    writes: ["fulfilled", "rejected"],
    text: "one",
    closes: 1,
    before: "old sigma",
    alias: "new sigma",
    distinct: "distinct",
    ambiguous: true,
  });
} finally {
  await browser.close();
}

console.log("provider list browser ok");
