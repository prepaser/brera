import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const root = resolve(import.meta.dirname, "..");
const { outputFiles: [{ text: bundle }] } = await build({
  stdin: { contents: 'export { ProjectHost } from "./web/runtime/project.ts";', resolveDir: root },
  plugins: [{
    name: "small-bitmap-budget",
    setup(build) {
      build.onLoad({ filter: /[\\/]web[\\/]runtime[\\/]project\.ts$/ }, async ({ path }) => {
        const source = await readFile(path, "utf8");
        const original = "const MAX_CLIENT_BACKGROUND_BITMAP_PIXELS = MAX_GRAPHICS_TOTAL_PIXELS;";
        assert.ok(source.includes(original));
        return { contents: source.replace(original, "const MAX_CLIENT_BACKGROUND_BITMAP_PIXELS = 1;"), loader: "ts", resolveDir: dirname(path) };
      });
    },
  }],
  bundle: true,
  format: "iife",
  globalName: "SpriteMatrixTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html>");
  await page.addScriptTag({ content: bundle });
  const color = await page.evaluate(async () => {
    const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGNYtfsMg6CScQMAEM4DGJcRC0gAAAAASUVORK5CYII="), (c) => c.charCodeAt(0));
    const files = new Map([
      ["resources/a.csv", new TextEncoder().encode("H,image.png,0,0,1,1\n")],
      ["resources/image.png", png],
    ]);
    const provider = {
      kind: "http", identity: "crop-matrix", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        return path === "" ? [{ path: "resources", directory: true }] : path === "resources" ? [...files.keys()].map((path) => ({ path, directory: false })) : [];
      },
      async readFile(path) { return files.get(path) ?? null; },
    };
    const host = new SpriteMatrixTest.ProjectHost(provider, () => true);
    const int = (value) => ({ type: "int", value });
    const matrix = Array(25).fill(0);
    for (const index of [0, 6, 12, 18, 23, 24]) matrix[index] = 256;
    try {
      await host.graphics("create", [int(1), int(1), int(1)]);
      await host.graphics("drawSprite", [int(1), { type: "string", value: "H" }, int(0), int(0), int(1), int(1), ...matrix.map(int)]);
      return await host.graphics("getColor", [int(1), int(0), int(0)]);
    } finally {
      host.dispose();
    }
  });
  assert.equal(color, 0xffaabbcc);
} finally {
  await browser.close();
}
console.log("sprite matrix crop browser ok");
