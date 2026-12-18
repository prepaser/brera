import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = "build/runtime/html-alignment-browser.js";
await build({
  stdin: { contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts";', resolveDir: process.cwd() },
  bundle: true, format: "iife", globalName: "BreraAlignmentTest", platform: "browser", outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 800, height: 1200 } });
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const events = [];
    let finish;
    const completed = new Promise(resolve => { finish = resolve; });
    const runtime = await Brera.createRuntime({
      onEvent(event) {
        events.push(event);
        if (event.type === "halt" || event.type === "fault") finish(event);
      },
    });
    let timer;
    try {
      await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/ALIGNMENT.ERB", layer: 0, text: `@SYSTEM_TITLE
PRINTL ALIGNMENT_START
HTML_PRINT "<p align='center'><img src='face' width='100px' height='100px'></p>"
HTML_PRINT "<p align='right'><nobr><img src='face' width='100px' height='100px'>"
HTML_PRINT "<p align='center'>CENTER_TEXT</p>"
HTML_PRINT "<p align='right'>RIGHT_TEXT</p>"
HTML_PRINT "<p align='center'><shape type='space' param='100px'></p>"
HTML_PRINT "<p align='right'><shape type='rect' param='100px'></p>"
PRINTL AFTER_HTML_LEFT
ALIGNMENT RIGHT
HTML_PRINT "<img src='face' width='100px' height='100px'>"
HTML_PRINT "<shape type='rect' param='100px'>"
PRINTL AFTER_HTML_RIGHT
PRINT_IMG "face", 100px, 100px
PRINTL
ALIGNMENT CENTER
HTML_PRINT "<p align='right'><img src='face' width='100px' height='100px'></p>", 1
PRINTL
PRINT BUFFERED_TEXT
ALIGNMENT RIGHT
PRINTL
HTML_PRINT_ISLAND "<p align='center'><img src='face' width='100px' height='100px'></p>"
HTML_PRINT_ISLAND "<p align='right'><img src='face' width='100px' height='100px'></p><br>"
RETURN
` }] });
      await runtime.start();
      const terminal = await Promise.race([completed, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("alignment runtime timed out")), 15000);
      })]);
      if (terminal.type !== "halt") throw new Error(JSON.stringify(terminal));
    } finally {
      clearTimeout(timer);
      runtime.dispose();
    }
    const model = new BreraAlignmentTest.ConsoleModel();
    for (const event of events) if (event.type === "outputBatch") model.apply(event.ops);
    const start = model.lines.findIndex(line => line.text === "ALIGNMENT_START");
    if (start < 0) throw new Error("alignment program did not run");
    const output = document.createElement("section");
    const island = document.createElement("section");
    for (const element of [output, island]) {
      element.className = "console emuera-sized";
      element.style.cssText = "position:relative;width:600px;max-width:none;height:auto;min-height:0;max-height:none;padding:0;border:0;flex:none;scrollbar-gutter:auto;overflow:visible;--emuera-font-size:18px;--emuera-line-height:18px";
      document.body.append(element);
    }
    const imageUrl = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'><rect width='100' height='100' fill='white'/></svg>";
    for (const [element, lines] of [[output, model.lines.slice(start + 1)], [island, model.islandLines]]) {
      const renderer = new BreraAlignmentTest.ConsoleRenderer(element);
      renderer.setImageResolver(async () => ({ url: imageUrl, width: 100, height: 100, x: 0, y: 0 }));
      renderer.render(lines);
    }
    await new Promise(requestAnimationFrame);
    await Promise.all([...output.querySelectorAll("img"), ...island.querySelectorAll("img")].map(image => image.decode()));
    const measure = row => {
      const child = row.firstElementChild;
      const bounds = row.getBoundingClientRect();
      const content = child?.getBoundingClientRect();
      return { alignment: getComputedStyle(row).textAlign, rowLeft: bounds.left, rowWidth: bounds.width,
        childLeft: content?.left, childWidth: content?.width, text: row.textContent,
        image: child?.classList.contains("console-image"), shape: child?.classList.contains("console-space") || child?.classList.contains("console-rectangle") };
    };
    return {
      rows: [...output.children].map(measure),
      islands: [...island.children].map(measure),
    };
  });
  function assertAligned(row, alignment) {
    assert.ok(row);
    assert.equal(row.alignment, alignment, JSON.stringify(row));
    assert.ok(Number.isFinite(row.childLeft));
    assert.ok(row.childWidth > 0);
    if (row.image || row.shape) assert.equal(row.childWidth, 100);
    const offset = alignment === "left" ? 0 : (row.rowWidth - row.childWidth) / (alignment === "center" ? 2 : 1);
    assert.ok(Math.abs(row.childLeft - row.rowLeft - offset) <= 1, JSON.stringify(row));
  }
  assert.equal(result.rows.length, 13, JSON.stringify(result));
  ["center", "right", "center", "right", "center", "right", "left", "left", "left", "right", "right", "center", "right"]
    .forEach((alignment, index) => assertAligned(result.rows[index], alignment));
  assert.equal(result.islands.length, 2);
  assertAligned(result.islands[0], "center");
  assertAligned(result.islands[1], "right");
} finally {
  await browser.close();
}
console.log("HTML alignment browser ok");
