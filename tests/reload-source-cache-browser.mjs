import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: `
      export { LocalSourceCache } from "./web/runtime/local-source-cache.ts";
      export { LocalFileProvider } from "./web/runtime/provider-local.ts";
      export { scanProviderBundleSnapshot } from "./web/runtime/project-scan.ts";
      export { createReloadWatch, rebuildStable, sameReloadRevision } from "./web/runtime/reload-watch.ts";
    `,
    resolveDir: process.cwd(),
    sourcefile: "reload-source-cache-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "ReloadCacheTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.route("https://reload.test/**", route =>
    route.fulfill({ status: 200, contentType: "text/html", body: "<!doctype html>" }));
  await page.goto("https://reload.test/");
  await page.addScriptTag({ content: bundle.outputFiles[0].text });

  const result = await page.evaluate(async () => {
    const { LocalSourceCache, LocalFileProvider, scanProviderBundleSnapshot,
      createReloadWatch, rebuildStable, sameReloadRevision } = ReloadCacheTest;
    const root = await (await navigator.storage.getDirectory()).getDirectoryHandle("reload", { create: true });
    const file = await root.getFileHandle("MAIN.ERB", { create: true });
    const write = async text => {
      const output = await file.createWritable();
      await output.write(text);
      await output.close();
    };
    const originalGet = FileSystemFileHandle.prototype.getFile;
    const originalRead = Blob.prototype.arrayBuffer;
    let reads = 0;
    FileSystemFileHandle.prototype.getFile = async function (...args) {
      const current = await originalGet.apply(this, args);
      return new File([current], current.name, { lastModified: 1 });
    };
    Blob.prototype.arrayBuffer = function (...args) {
      reads++;
      return originalRead.apply(this, args);
    };
    try {
      await write("@ONE\nRETURN\n");
      const provider = new LocalFileProvider(root);
      const initial = await scanProviderBundleSnapshot(provider);
      const watch = createReloadWatch(provider, initial, null, "test", [], {
        isDesktop: () => false,
        debugMode: () => false,
        activeFingerprint: () => undefined,
      });
      const signal = new AbortController().signal;
      const baseline = await watch.revision({ signal });
      watch.acceptResources(baseline);
      await write("@TWO\nRETURN\n");
      const localSources = new LocalSourceCache(signal, { persistent: false });
      reads = 0;
      const observed = await watch.revision({ signal, localSources });
      const observedReads = reads;
      const stable = await rebuildStable(watch, () => true, signal, localSources);
      const buildReads = reads - observedReads;
      if (!stable) throw new Error("Reload did not produce a candidate");
      localSources.discard();
      await write("@SIX\nRETURN\n");
      const final = await watch.revision({ signal }, stable.build);
      return {
        observedReads,
        buildReads,
        finalReads: reads - observedReads - buildReads,
        changed: !sameReloadRevision(baseline, observed),
        rejected: !sameReloadRevision(stable.revision, final),
      };
    } finally {
      FileSystemFileHandle.prototype.getFile = originalGet;
      Blob.prototype.arrayBuffer = originalRead;
    }
  });
  assert.deepEqual(result, { observedReads: 1, buildReads: 0, finalReads: 1, changed: true, rejected: true });
  console.log("reload source cache ok");
} finally {
  await browser.close();
}
