import assert from 'node:assert/strict';
import { build } from 'esbuild';
import { launchChromium } from './lib/browser.mjs';

const bundle = await build({
  stdin: {
    contents: 'export { WebDavFileProvider } from "./web/runtime/provider-webdav.ts"; export { activeWebDavTemporaryCleanups } from "./web/runtime/provider-webdav-state.ts";',
    resolveDir: process.cwd(),
    sourcefile: "provider-webdav-lease-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "WebDavLeaseTest",
  platform: "browser",
  write: false,
});
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.route("https://provider.test/**", (route) => route.fulfill({ status: 200, contentType: "text/html", body: "<!doctype html>" }));
  await page.goto("https://provider.test/");
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const results = await page.evaluate(async () => {
    const { WebDavFileProvider, activeWebDavTemporaryCleanups } = WebDavLeaseTest;
    const nativeTimeout = window.setTimeout;
    const renewalTimers = [];
    window.setTimeout = (callback, delay, ...args) => {
      if (delay === 60_000) {
        const timer = { callback };
        renewalTimers.push(timer);
        return timer;
      }
      return nativeTimeout(callback, delay, ...args);
    };
    let triggerRenewal = false;
    let renewalFired = 0;
    const originalOpen = indexedDB.open.bind(indexedDB);
    indexedDB.open = (...args) => {
      if (triggerRenewal && args[0] === 'brera-webdav-cleanups') {
        triggerRenewal = false;
        renewalFired++;
        renewalTimers.at(-1).callback();
      }
      return originalOpen(...args);
    };
    const results = [];
    for (const scenario of ['normal', 'renewal', 'renewal-first', 'foreign']) {
      const injectConflict = scenario === 'renewal';
      const identity = `lease-race-browser-${scenario}`;
      const files = new Map([['/game/sav/game.sav', { data: 'old', etag: '"old"' }]]);
      let revision = 0;
      let injected = false;
      window.fetch = async (input, options = {}) => {
        const path = decodeURIComponent(new URL(input).pathname);
        const method = options.method ?? 'GET';
        if (method === 'MKCOL') return new Response(null, { status: 405 });
        if (method === 'GET' || method === 'HEAD') {
          const file = files.get(path);
          if (!file) return new Response(null, { status: 404 });
          return new Response(method === 'HEAD' ? null : file.data, { status: 200, headers: { etag: file.etag } });
        }
        if (method === 'PUT') {
          const data = new TextDecoder().decode(options.body);
          const etag = `"write-${++revision}"`;
          files.set(path, { data, etag });
          return new Response(null, { status: 201, headers: { etag } });
        }
        if (method === 'MOVE') {
          const file = files.get(path);
          const destination = decodeURIComponent(new URL(options.headers.Destination).pathname);
          if (!file || files.has(destination)) return new Response(null, { status: 412 });
          files.delete(path);
          files.set(destination, file);
          if (injectConflict && destination.endsWith('.previous')) {
            triggerRenewal = true;
            injected = true;
          }
          if (scenario === 'renewal-first' && destination.endsWith('.previous')) {
            injected = true;
            renewalFired++;
            renewalTimers.at(-1).callback();
            await Promise.resolve();
          }
          if (scenario === 'foreign' && destination.endsWith('.previous')) {
            const database = await new Promise((resolve, reject) => {
              const request = originalOpen('brera-webdav-cleanups');
              request.onsuccess = () => resolve(request.result);
              request.onerror = () => reject(request.error);
            });
            await new Promise((resolve, reject) => {
              const transaction = database.transaction('entries', 'readwrite');
              const store = transaction.objectStore('entries');
              const request = store.getAll();
              request.onsuccess = () => {
                const entry = request.result.find(item => item.provider === identity && item.path.endsWith('.previous'));
                store.put({ ...entry, owner: 'other session', updatedAt: entry.updatedAt + 1, leaseUntil: Date.now() + 300_000 });
              };
              transaction.oncomplete = resolve;
              transaction.onerror = () => reject(transaction.error);
              transaction.onabort = () => reject(transaction.error);
            });
            database.close();
          }
          return new Response(null, { status: 201, headers: { etag: file.etag } });
        }
        if (method === 'DELETE') {
          if (!files.has(path)) return new Response(null, { status: 404 });
          files.delete(path);
          return new Response(null, { status: 204 });
        }
        throw new Error(`unexpected ${method} ${path}`);
      };
      const provider = new WebDavFileProvider('http://example.test/game/', identity);
      await new Promise(resolve => nativeTimeout(resolve, 50));
      let error = null;
      try { await provider.writeFileAtomic('sav/game.sav', new TextEncoder().encode('new')); }
      catch (caught) { error = caught.message; }
      const stored = [...files].map(([path, file]) => ({ path: path.replace(/\.brera-[^.]+\.tmp/, '.brera-<id>.tmp'), data: file.data }));
      const active = [...activeWebDavTemporaryCleanups.keys()].filter(key => key.startsWith(identity)).length;
      results.push({ scenario, injected, renewalFired, error, stored, active });
    }
    return results;
  });
  console.log('WebDAV lease renewal browser ok');
  assert.equal(results[0].error, null);
  assert.deepEqual(results[0].stored, [{ path: '/game/sav/game.sav', data: 'new' }]);
  assert.equal(results[0].active, 0);
  assert.equal(results[1].injected, true);
  assert.equal(results[1].renewalFired, 1);
  assert.equal(results[1].error, null);
  assert.equal(results[1].active, 0);
  assert.deepEqual(results[1].stored, [{ path: '/game/sav/game.sav', data: 'new' }]);
  assert.equal(results[2].injected, true);
  assert.equal(results[2].renewalFired, 2);
  assert.equal(results[2].error, null);
  assert.equal(results[2].active, 0);
  assert.deepEqual(results[2].stored, [{ path: '/game/sav/game.sav', data: 'new' }]);
  assert.match(results[3].error, /journal changed/);
  assert.equal(results[3].active, 0);
  assert(results[3].stored.some(file => file.path.endsWith('.previous') && file.data === 'old'));
} finally {
  await browser.close();
}
