import assert from "node:assert/strict";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";
import { installWebDavRoute } from "./lib/era-provider-harness.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const projectPath = await makeWorkspaceTemp("brera-save-webdav-");
let browser;
let harness;
try {
  await mkdir(join(projectPath, "sav"));
  for (const name of ["a.sav", "b.sav", "Case.sav"]) await writeFile(join(projectPath, "sav", name), "old");
  for (let i = 0; i < 9; i++) await writeFile(join(projectPath, "sav", `large${i}.sav`), Buffer.alloc(2 * 1024 * 1024, i));
  browser = await launchChromium();
  const page = await browser.newPage();
  harness = await installWebDavRoute(page, { projectPath });
  await page.goto(harness.url);
  const bundle = await build({
    stdin: { contents: `export { WebDavFileProvider } from "./web/runtime/provider-webdav.ts"; export { ProjectFileStore } from "./web/runtime/project-file.ts"; export { importSaves } from "./web/runtime/save-transfer.ts"; export { writeZipStream } from "./web/runtime/extension-zip.ts";`, resolveDir: process.cwd(), loader: "ts" },
    bundle: true, format: "iife", globalName: "SaveImportTest", platform: "browser", write: false,
  });
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const run = async (names, edit) => page.evaluate(async ({ url, names, edit }) => {
    const provider = new SaveImportTest.WebDavFileProvider(url);
    const store = new SaveImportTest.ProjectFileStore(provider, () => false);
    const archive = await SaveImportTest.writeZipStream(names.map(name => `sav/${name}`), async () => new TextEncoder().encode("new"));
    const calls = [];
    const original = fetch;
    globalThis.fetch = async (input, options = {}) => {
      calls.push([options.method ?? "GET", new URL(input).pathname, options.headers?.["If-Match"]]);
      return original(input, options);
    };
    try {
      let error = "";
      let done;
      try {
        done = await SaveImportTest.importSaves(store, new File([archive], "saves.zip"), {
          useSaveFolder: true,
          async confirmOverwrite() {
            if (edit === "rename") {
              await original(`${url}sav/Case.sav`, { method: "MOVE", headers: { Destination: `${url}sav/CASE.sav`, Overwrite: "F" } });
            } else if (edit) {
              await original(`${url}sav/${edit}`, { method: "PUT", body: "external" });
            }
            return true;
          },
        });
      } catch (reason) { error = String(reason); }
      return { done, error, calls };
    } finally { globalThis.fetch = original; }
  }, { url: harness.url, names, edit });

  const success = await run(["a.sav", "b.sav"]);
  assert.deepEqual(success.done, ["sav/a.sav", "sav/b.sav"]);
  assert.equal(success.calls.filter(([method]) => method === "PROPFIND").length, 6);
  assert.equal(success.calls.filter(([method]) => method === "GET").length, 2);
  assert.ok(success.calls.filter(([method]) => method === "PUT").every(([, , etag]) => /^".+"$/.test(etag)));

  const conflict = await run(["a.sav", "b.sav"], "b.sav");
  assert.match(conflict.error, /stopped after 1 of 2 files/);
  assert.equal((await page.evaluate(async url => (await fetch(`${url}sav/b.sav`)).text(), harness.url)), "external");
  const missing = await run(["a.sav", "new.sav"], "new.sav");
  assert.match(missing.error, /stopped after 1 of 2 files/);
  assert.equal((await page.evaluate(async url => (await fetch(`${url}sav/new.sav`)).text(), harness.url)), "external");
  const casing = await run(["case.sav"]);
  assert.deepEqual(casing.done, ["sav/case.sav"]);
  assert.equal(casing.calls.filter(([method]) => method === "GET").length, 1);
  assert.equal(casing.calls.find(([method]) => method === "PUT")[1].endsWith("/sav/Case.sav"), true);
  const renamed = await run(["case.sav"], "rename");
  assert.deepEqual(renamed.done, ["sav/case.sav"]);
  assert.equal(renamed.calls.filter(([method]) => method === "GET").length, 2);
  assert.equal(renamed.calls.find(([method]) => method === "PUT")[1].endsWith("/sav/CASE.sav"), true);
  const large = await run(Array.from({ length: 9 }, (_, i) => `large${i}.sav`));
  assert.equal(large.done.length, 9);
  assert.equal(large.calls.filter(([method]) => method === "GET").length, 10);
  console.log("WebDAV save import ok");
} finally {
  await harness?.cleanup().catch(() => {});
  await browser?.close().catch(() => {});
  await rm(projectPath, { recursive: true, force: true });
}
