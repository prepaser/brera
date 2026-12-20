import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/editor-test.js";
await build({
  stdin: {
    contents:
      'export { RuntimeEditor } from "./web/runtime/editor.ts"; export { createRuntimeController, RuntimeSession, mutateRuntimeVariables, snapshotRuntime, restoreRuntime } from "./web/runtime/controller.ts"; export { decodePacket } from "./web/runtime/protocol.ts"; export { coordinateSessionOperation } from "./web/runtime/session-operations.ts";',
    resolveDir: process.cwd(),
    sourcefile: "editor-test-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraEditorTest",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"editor-test"' },
});

const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await page.setContent(`
    <main class="app"><button id="open-editor" hidden disabled>Editor</button>
      <section id="editor-panel" hidden><button id="close-editor">Close</button>
        <p id="editor-status"></p>
        <div role="tablist"><button class="editor-tab-btn active" data-tab="vars" role="tab" aria-selected="true" aria-controls="editor-tab-vars"></button>
        <button class="editor-tab-btn" data-tab="source" role="tab" aria-selected="false" aria-controls="editor-tab-source" tabindex="-1"></button>
        <button class="editor-tab-btn" data-tab="debugger" role="tab" aria-selected="false" aria-controls="editor-tab-debugger" tabindex="-1"></button>
        <button class="editor-tab-btn" data-tab="diagnostics" role="tab" aria-selected="false" aria-controls="editor-tab-diagnostics" tabindex="-1"></button></div>
        <section id="editor-tab-vars" class="editor-tab-pane" role="tabpanel">
          <input id="editor-var-filter"><button id="editor-vars-refresh"></button><button id="editor-vars-apply" disabled></button>
          <div id="editor-var-list"></div>
        </section>
        <section id="editor-tab-source" class="editor-tab-pane" role="tabpanel" hidden>
          <select id="editor-stack-frame"></select><input id="editor-raw-source" type="checkbox">
          <button id="editor-source-refresh"></button><button id="editor-source-save"></button><p id="editor-scene-meta"></p>
          <pre id="editor-source-lines"></pre><textarea id="editor-source"></textarea>
        </section>
        <section id="editor-tab-debugger" class="editor-tab-pane" role="tabpanel" hidden>
          <button id="editor-debug-pause"></button><button id="editor-debug-continue"></button>
          <button id="editor-debug-into"></button><button id="editor-debug-over"></button><button id="editor-debug-out"></button>
          <p id="editor-debug-status"></p><div id="editor-breakpoints"></div>
          <input id="editor-watch-input"><button id="editor-watch-add"></button><div id="editor-watches"></div>
          <div id="editor-variable-diff"></div>
        </section>
        <section id="editor-tab-diagnostics" class="editor-tab-pane" role="tabpanel" hidden>
          <button id="editor-diagnostics-refresh"></button>
          <button id="editor-replay-record">Record</button><button id="editor-replay-export" disabled>Export</button>
          <button id="editor-replay-import">Import</button><input id="editor-replay-file" type="file"><p id="editor-replay-status"></p>
          <button id="editor-replay-recent"></button><button id="editor-diagnostics-export"></button>
          <div id="editor-diagnostics-list"></div>
        </section>
      </section>
    </main>
  `);
  await page.addStyleTag({ path: "runtime/style.css" });
  await page.addScriptTag({ path: script });
  await page.evaluate(() => {
    const editor = new BreraEditorTest.RuntimeEditor();
    const runtime = {
      inspect: async () => ({
        variables: new Map([
          ["MONEY", { type: "int", value: globalThis.moneyValue ?? 1200n }],
          ["NAME", { type: "string", value: "TestSubject" }],
          ...(globalThis.extraVariable ? [["EXTRA", { type: "int", value: 7n }]] : []),
        ]),
        frames: [
          {
            function: "SYSTEM_TITLE",
            span: { source: 1, line: 2, column: 1, length: 5 },
          },
        ],
        sources: [
          "ERB/TITLE.ERB",
          "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB",
        ],
        approximations: [
          {
            builtin: "CHKFONT",
            reason: "browser font lookup",
            span: { source: 1, line: 2, column: 1, length: 5 },
            count: 3,
          },
        ],
        compileStats: {
          sourceCount: 2,
          sourceBytes: 42,
          functionCount: 2,
          callableFunctions: 1,
          skippedFunctions: 1,
          instructionCount: 4,
        },
        skippedFunctions: [
          {
            name: "BROKEN",
            span: { source: 1, line: 1, column: 1, length: 7 },
            diagnostics: [
              {
                severity: "error",
                code: "E_PARSE",
                message: "broken fixture",
                span: { source: 1, line: 2, column: 1, length: 5 },
              },
            ],
          },
        ],
        execution: {
          functions: ["SYSTEM_TITLE"],
          builtins: ["CHKFONT"],
          specialCapabilities: ["font"],
        },
      }),
    };
    globalThis.allowRawWrite = false;
    globalThis.rawWriteTarget = {
      label: "Project · test",
      get writable() { return globalThis.allowRawWrite; },
      async write() {},
    };
    editor.attach(
      runtime,
      {
        profile: "emuEe",
        sources: [
          { path: "ERB/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT base\n", layer: 0 },
          { path: "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT patched\n", layer: 10 },
        ],
      },
      {
        raw: [
          { path: "ERB/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT base\n", layer: 0 },
          { path: "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT raw\n", layer: 10 },
        ],
        targets: [
          { label: "Project · http", writable: false, async write() {} },
          { label: "Extension · http", writable: false, async write() {} },
        ],
        build(raw) {
          return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) };
        },
      },
      [
        {
          severity: "warning",
          code: "W_TEST",
          message: "test warning",
          span: { source: 1, line: 2, column: 1, length: 5 },
        },
        {
          severity: "warning",
          code: "W_PROJECT",
          message: "project warning",
          span: { source: 0, line: 0, column: 0, length: 0 },
        },
      ],
      {
        async start() { globalThis.replayCalls = [...(globalThis.replayCalls ?? []), "start"]; },
        async stopAndExport() { globalThis.replayCalls.push("stop"); },
        async importAndReplay(file) {
          globalThis.replayCalls.push(`import:${file.name}`);
          if (globalThis.gateReplayImport) await new Promise((resolve) => { globalThis.releaseReplayImport = resolve; });
        },
        cancelImport() { globalThis.replayCalls.push("cancel-import"); globalThis.releaseReplayImport?.(); },
        async exportRecent() { globalThis.replayCalls.push("recent"); },
        async exportDiagnostics() { globalThis.replayCalls.push("diagnostics"); },
        recentStatus() { return { steps: 1, bytes: 4 }; },
        cancel() { globalThis.replayCalls.push("cancel"); },
      },
    );
    globalThis.editor = editor;
  });
  assert.equal(await page.locator("#open-editor").isEnabled(), true);
  await page.locator("#open-editor").click();
  await page.waitForFunction(() => document.querySelectorAll(".editor-var-row").length === 2);
  const hiddenEditorChanges = await page.evaluate(async () => {
    const targets = [document.querySelector("#editor-stack-frame"), document.querySelector("#editor-diagnostics-list")];
    const observer = new MutationObserver(() => {});
    for (const target of targets) observer.observe(target, { childList: true, subtree: true });
    globalThis.editor.close();
    await globalThis.editor.refresh();
    const changes = observer.takeRecords().length;
    observer.disconnect();
    await globalThis.editor.open();
    return changes;
  });
  assert.equal(hiddenEditorChanges, 0);
  const composingEscape = await page.locator("#editor-var-filter").evaluate((input) => {
    input.focus();
    const event = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true, isComposing: true });
    input.dispatchEvent(event);
    return { hidden: document.querySelector("#editor-panel").hidden, prevented: event.defaultPrevented };
  });
  assert.deepEqual(composingEscape, { hidden: false, prevented: false });
  assert.match(await page.locator("#editor-status").textContent(), /2 variables · 1 frames/);
  assert.equal(await page.locator("#editor-var-list input").first().inputValue(), "1200");
  assert.equal(await page.locator("#editor-var-list input").first().isEditable(), true);
  const moneyField = page.locator("#editor-var-list input").first();
  await moneyField.focus();
  await moneyField.evaluate((field) => { field.setSelectionRange(1, 2); globalThis.moneyField = field; });
  await page.evaluate(async () => { globalThis.moneyValue = 1201n; globalThis.extraVariable = true; await globalThis.editor.refresh(); });
  assert.deepEqual(await moneyField.evaluate((field) => ({ same: field === globalThis.moneyField, focused: document.activeElement === field, value: field.value, start: field.selectionStart, end: field.selectionEnd })), { same: true, focused: true, value: "1201", start: 1, end: 2 });
  await page.evaluate(async () => { globalThis.moneyValue = 1200n; globalThis.extraVariable = false; await globalThis.editor.refresh(); });
  assert.equal(await moneyField.evaluate((field) => field === globalThis.moneyField && document.activeElement === field), true);
  await moneyField.dispatchEvent("compositionstart");
  await page.evaluate(async () => { globalThis.moneyValue = 1201n; await globalThis.editor.refresh(); });
  assert.equal(await moneyField.inputValue(), "1200");
  await moneyField.evaluate((field) => { field.value = "12002"; field.dispatchEvent(new Event("input", { bubbles: true })); field.dispatchEvent(new Event("compositionend", { bubbles: true })); });
  assert.equal(await moneyField.evaluate((field) => field.classList.contains("editor-conflict")), true);
  await moneyField.fill("1201");
  await page.evaluate(async () => { globalThis.moneyValue = 1200n; await globalThis.editor.refresh(); });
  assert.equal(await page.locator("#editor-vars-apply").isDisabled(), true);
  await page.locator("#editor-var-list input").first().fill("1300");
  await page.evaluate(() => globalThis.editor.refresh());
  assert.equal(await page.locator("#editor-var-list input").first().inputValue(), "1300");

  await page.locator('[data-tab="source"]').click();
  const stableSourceOptions = await page.evaluate(async () => {
    const selector = document.querySelector("#editor-stack-frame");
    const options = [...selector.options];
    await globalThis.editor.refresh();
    return options.length > 0 && options.every((option, index) => selector.options[index] === option);
  });
  assert.equal(stableSourceOptions, true);
  assert.equal(await page.locator('[data-tab="source"]').getAttribute("aria-selected"), "true");
  assert.equal(await page.locator('[data-tab="vars"]').getAttribute("aria-selected"), "false");
  await page.locator('[data-tab="source"]').press("ArrowRight");
  assert.equal(await page.locator('[data-tab="debugger"]').evaluate((element) => element === document.activeElement), true);
  assert.equal(await page.locator("#editor-tab-debugger").isVisible(), true);
  await page.locator('[data-tab="debugger"]').press("Home");
  assert.equal(await page.locator('[data-tab="vars"]').evaluate((element) => element === document.activeElement), true);
  assert.equal(await page.locator("#editor-tab-vars").isVisible(), true);
  await page.locator('[data-tab="source"]').click();
  assert.equal(await page.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nPRINT patched\n");
  assert.equal(await page.locator("#editor-source").isEditable(), true);
  assert.equal(await page.locator("#editor-source-save").isEnabled(), true);
  assert.match(await page.locator("#editor-scene-meta").textContent(), /W_TEST 2:1/);
  assert.doesNotMatch(await page.locator("#editor-scene-meta").textContent(), /W_PROJECT/);
  assert.equal(
    (await page.locator("#editor-source-lines").textContent()).split("\n").map((line) => line.trim()).join("\n"),
    "1\n2\n3",
  );
  const gutterEdits = await page.evaluate(() => {
    const source = document.querySelector("#editor-source");
    const gutter = document.querySelector("#editor-source-lines");
    const observer = new MutationObserver(() => {});
    observer.observe(gutter, { childList: true, characterData: true, subtree: true });
    const edit = (start, end, text) => {
      source.setSelectionRange(start, end);
      source.dispatchEvent(new InputEvent("beforeinput", { bubbles: true, inputType: "insertText", data: text }));
      source.setRangeText(text, start, end, "end");
      source.dispatchEvent(new Event("input", { bubbles: true }));
      source.dispatchEvent(new Event("select"));
    };
    edit(source.value.length, source.value.length, "x");
    observer.takeRecords();
    edit(source.value.length, source.value.length, "x");
    const unchanged = observer.takeRecords().length === 0;
    edit(0, 0, "\n");
    const inserted = { lines: gutter.textContent.split("\n").length, label: gutter.getAttribute("aria-label") };
    edit(0, 1, "");
    const removed = { lines: gutter.textContent.split("\n").length, label: gutter.getAttribute("aria-label") };
    observer.disconnect();
    return { unchanged, inserted, removed };
  });
  assert.equal(gutterEdits.unchanged, true);
  assert.deepEqual(gutterEdits.inserted, { lines: 4, label: null });
  assert.deepEqual(gutterEdits.removed, { lines: 3, label: null });
  await page.locator("#editor-source").fill("@SYSTEM_TITLE\nPRINT draft\n");
  await page.evaluate(() => globalThis.editor.refresh());
  assert.equal(await page.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nPRINT draft\n");
  assert.match(await page.locator("#editor-scene-meta").textContent(), /Unsaved edit/);
  await page.evaluate(() =>
    globalThis.editor.acceptExternalReload(
      {
        profile: "emuEe",
        sources: [
          { path: "ERB/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT base\n", layer: 0 },
          { path: "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT external\n", layer: 10 },
        ],
      },
      {
        raw: [
          { path: "ERB/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT base\n", layer: 0 },
          { path: "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB", text: "@SYSTEM_TITLE\nPRINT raw\n", layer: 10 },
        ],
        targets: [{ label: "Project · test", writable: false, async write() {} }, globalThis.rawWriteTarget],
        build(raw) {
          return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) };
        },
      },
      [
        {
          severity: "warning",
          code: "W_TEST",
          message: "test warning",
          span: { source: 1, line: 2, column: 1, length: 5 },
        },
      ],
    ),
  );
  assert.equal(await page.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nPRINT draft\n");
  assert.match(await page.locator("#editor-scene-meta").textContent(), /source changed externally/);
  await page.locator("#editor-source-save").click();
  await page.waitForFunction(() =>
    document.querySelector("#editor-status")?.textContent?.includes("Source changed externally"),
  );
  assert.equal(await page.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nPRINT draft\n");
  await page.locator('[data-tab="diagnostics"]').click();
  assert.equal(await page.locator(".editor-diagnostic-row").count(), 3);
  assert.match(
    await page.locator("#editor-diagnostics-list").textContent(),
    /CHKFONT.*browser font lookup.*3 calls/s,
  );
  const diagnosticLayout = await page.locator(".editor-diagnostic-row").first().evaluate((row) => {
    const message = row.querySelector(".editor-diagnostic-message");
    const location = row.querySelector(".editor-diagnostic-location");
    const messageBox = message.getBoundingClientRect();
    const locationBox = location.getBoundingClientRect();
    return {
      separated: messageBox.right <= locationBox.left,
      messageWidth: messageBox.width,
      locationClipped: location.scrollWidth > location.clientWidth,
      locationTitle: location.title,
    };
  });
  assert.equal(diagnosticLayout.separated, true);
  assert.ok(diagnosticLayout.messageWidth > 0);
  assert.equal(diagnosticLayout.locationClipped, true);
  assert.match(diagnosticLayout.locationTitle, /very\/long.*TITLE\.ERB:2:1/);
  await page.evaluate(() => globalThis.editor.handleEvent({
    type: "fault",
    fault: {
      code: "E_COLOR_RANGE",
      message: "color value must be in 0x000000..=0xFFFFFF",
      span: { source: 1, line: 3, column: 2, length: 4 },
      function: "MAP_DISPLAY",
      frames: [],
      variable: "C_PLANT",
      indices: [1],
    },
  }));
  assert.equal(await page.locator(".editor-diagnostic-row").count(), 4);
  assert.match(
    await page.locator("#editor-diagnostics-list").textContent(),
    /E_COLOR_RANGE.*MAP_DISPLAY.*C_PLANT:1/s,
  );
  assert.equal(
    await page.locator(".editor-diagnostic-row").first().locator(".editor-diagnostic-location").textContent(),
    "ERB/a/very/long/project/source/path/that/must/not/cover/the/message/TITLE.ERB:3:2",
  );
  await page.evaluate(() => globalThis.editor.handleEvent({ type: "needInput" }));
  assert.equal(await page.locator(".editor-diagnostic-row").count(), 3);
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.includes("Recording"));
  await page.locator("#editor-replay-export").click();
  await page.evaluate(() => globalThis.editor.resetReplayControls("Replay cancelled externally."));
  assert.equal(await page.locator("#editor-replay-record").isEnabled(), true);
  assert.equal(await page.locator("#editor-replay-export").isDisabled(), true);
  assert.equal(await page.locator("#editor-replay-status").textContent(), "Replay cancelled externally.");
  await page.locator("#editor-replay-file").setInputFiles({ name: "test.brera-replay", mimeType: "application/octet-stream", buffer: Buffer.from([1]) });
  await page.waitForFunction(() => globalThis.replayCalls?.length === 3);
  await page.locator("#editor-replay-recent").click();
  await page.locator("#editor-diagnostics-export").click();
  await page.waitForFunction(() => globalThis.replayCalls?.length === 5);
  assert.deepEqual(await page.evaluate(() => globalThis.replayCalls), ["start", "stop", "import:test.brera-replay", "recent", "diagnostics"]);
  await page.evaluate(() => { globalThis.gateReplayImport = true; });
  await page.locator("#editor-replay-file").setInputFiles({ name: "pending.brera-replay", mimeType: "application/octet-stream", buffer: Buffer.from([1]) });
  await page.waitForFunction(() => typeof globalThis.releaseReplayImport === "function");
  await page.evaluate(() => globalThis.editor.close());
  assert.equal(await page.evaluate(() => globalThis.replayCalls.at(-1)), "cancel-import");
  await page.waitForFunction(() => !document.querySelector("#editor-replay-import")?.disabled);
  await page.locator("#open-editor").click();
  assert.match(
    await page.locator("#editor-diagnostics-list").textContent(),
    /BROKEN.*E_PARSE.*broken fixture/s,
  );
  await page.locator('[data-tab="source"]').click();
  await page.locator("#editor-raw-source").check();
  assert.equal(await page.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nPRINT raw\n");
  assert.equal(await page.locator("#editor-source").isEditable(), false);
  assert.equal(await page.locator("#editor-source-save").isDisabled(), true);
  await page.evaluate(async () => {
    globalThis.allowRawWrite = true;
    await globalThis.editor.refresh();
  });
  assert.equal(await page.locator("#editor-source").isEditable(), true);

  await page.locator('[data-tab="vars"]').click();
  await page.locator("#editor-var-filter").fill("name");
  assert.equal(await page.locator(".editor-var-row").count(), 1);
  const resizeHandle = page.locator(".editor-resize-handle");
  assert.equal(await resizeHandle.getAttribute("role"), "separator");
  assert.equal(await resizeHandle.getAttribute("aria-orientation"), "vertical");
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "378");
  await resizeHandle.focus();
  await resizeHandle.press("ArrowLeft");
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "402");
  await resizeHandle.press("Home");
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "320");
  await resizeHandle.press("End");
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "580");
  await page.setViewportSize({ width: 600, height: 600 });
  await page.waitForFunction(
    () => document.querySelector(".editor-resize-handle")?.getAttribute("aria-valuenow") === "320",
  );
  assert.equal(await page.locator(".app").evaluate((app) => app.style.getPropertyValue("--editor-width")), "320px");
  await page.setViewportSize({ width: 900, height: 600 });
  await resizeHandle.press("End");
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "580");
  await page.locator("#close-editor").click();
  assert.equal(await page.locator("#editor-panel").isHidden(), true);
  assert.equal(
    await page.locator("#open-editor").evaluate((element) => element === document.activeElement),
    true,
  );
  await page.setViewportSize({ width: 600, height: 600 });
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "580");
  await page.locator("#open-editor").click();
  assert.equal(await resizeHandle.getAttribute("aria-valuenow"), "320");
  await page.evaluate(() => globalThis.editor.detach());
  assert.equal(await page.locator("#editor-source-lines").getAttribute("tabindex"), "-1");
  assert.equal(await page.locator("#editor-source-lines").getAttribute("aria-hidden"), "true");
  assert.equal(await page.locator("#editor-source-lines").getAttribute("role"), null);
  assert.equal(await page.locator("#editor-source-lines").getAttribute("aria-label"), null);
  assert.equal(await page.locator("#editor-source-lines").getAttribute("aria-pressed"), null);
  assert.equal((await page.evaluate(() => globalThis.replayCalls)).at(-1), "cancel");
  assert.equal(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("editor-root");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button><section id="editor-panel" hidden>
        <button id="editor-debug-pause"></button><button id="editor-debug-continue" disabled></button>
        <button id="editor-debug-into" disabled></button><button id="editor-debug-over" disabled></button>
        <button id="editor-debug-out" disabled></button><p id="editor-debug-status"></p>
      </section></main>`;
      const editor = new BreraEditorTest.RuntimeEditor(root);
      const runtime = {
        inspect: async () => ({
          variables: new Map(),
          frames: [],
          sources: ["ERB/ROOT.ERB"],
          approximations: [],
          compileStats: null,
          skippedFunctions: [],
          execution: { functions: [], builtins: [], specialCapabilities: [] },
        }),
      };
      editor.attach(
        runtime,
        { profile: "emuEe", sources: [] },
        { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) },
        [],
        { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} },
      );
      editor.handleEvent({
        type: "debugPause",
        reason: "pause",
        breakpointId: null,
        function: "SYSTEM_TITLE",
        span: { source: 0, line: 1, column: 1, length: 1 },
        depth: 1,
        fault: null,
      });
      await new Promise((resolve) => setTimeout(resolve, 0));
      return root.querySelector("#editor-debug-continue").disabled;
    }),
    false,
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("refresh-order");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button><section id="editor-panel">
        <p id="editor-status"></p><div id="editor-var-list"></div><button id="editor-vars-apply"></button>
      </section></main>`;
      const pending = [];
      const runtime = {
        inspect: () => new Promise((resolve) => pending.push(resolve)),
      };
      const inspection = (count) => ({
        variables: new Map(
          Array.from({ length: count }, (_, index) => [
            String(index),
            { type: "int", value: 0n },
          ]),
        ),
        frames: [],
        sources: [],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      });
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(
        runtime,
        { profile: "emuEe", sources: [] },
        { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) },
        [],
        { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} },
      );
      pending[0](inspection(0));
      await new Promise((resolve) => setTimeout(resolve, 0));
      const first = editor.refresh();
      const second = editor.refresh();
      pending[2](inspection(2));
      await second;
      const latest = root.querySelector("#editor-status").textContent;
      pending[1](inspection(1));
      await first;
      return { latest, final: root.querySelector("#editor-status").textContent };
    }),
    {
      latest: "2 variables · 0 frames",
      final: "2 variables · 0 frames",
    },
  );

  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("source-reset");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><p id="editor-status"></p>
        <select id="editor-stack-frame"></select><input id="editor-raw-source" type="checkbox">
        <textarea id="editor-source"></textarea><pre id="editor-source-lines"></pre>
        <p id="editor-scene-meta"></p><button id="editor-source-save"></button>
        </section></main>`;
      const inspection = {
        variables: new Map(),
        frames: [],
        sources: ["ERB/EDIT.ERB"],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      };
      const runtime = { inspect: async () => inspection };
      const bundle = {
        profile: "emuEe",
        sources: [{ path: "ERB/EDIT.ERB", text: "PRINTL source\n", layer: 0 }],
      };
      const workspace = {
        raw: [],
        targets: [],
        build: () => ({ profile: "emuEe", sources: [] }),
      };
      const replay = {
        async start() {}, async stopAndExport() {}, async importAndReplay() {},
        async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(runtime, bundle, workspace, [], replay);
      await editor.open();
      const before = {
        readOnly: root.querySelector("#editor-source").readOnly,
        saveDisabled: root.querySelector("#editor-source-save").disabled,
        gutterRole: root.querySelector("#editor-source-lines").getAttribute("role"),
      };
      inspection.sources.length = 0;
      await editor.refresh();
      return {
        before,
        after: {
          value: root.querySelector("#editor-source").value,
          readOnly: root.querySelector("#editor-source").readOnly,
          saveDisabled: root.querySelector("#editor-source-save").disabled,
          dirty: root.querySelector("#editor-source").className,
          gutterText: root.querySelector("#editor-source-lines").textContent,
          gutterRole: root.querySelector("#editor-source-lines").getAttribute("role"),
          gutterTabIndex: root.querySelector("#editor-source-lines").tabIndex,
          meta: root.querySelector("#editor-scene-meta").textContent,
        },
      };
    }),
    {
      before: { readOnly: false, saveDisabled: false, gutterRole: "button" },
      after: {
        value: "",
        readOnly: true,
        saveDisabled: true,
        dirty: "",
        gutterText: "",
        gutterRole: null,
        gutterTabIndex: -1,
        meta: "No source selected.",
      },
    },
  );

  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("replay-stop-fence");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><button id="editor-replay-record"></button>
        <button id="editor-replay-export"></button><button id="editor-replay-import"></button>
        <p id="editor-replay-status"></p></section></main>`;
      let release;
      let stops = 0;
      const pending = new Promise((resolve) => { release = resolve; });
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(
        {},
        { profile: "emuEe", sources: [] },
        { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) },
        [],
        {
          async start() {},
          async stopAndExport() { stops += 1; await pending; },
          async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {},
          recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
        },
      );
      root.querySelector("#editor-replay-record").click();
      await Promise.resolve();
      const exportButton = root.querySelector("#editor-replay-export");
      exportButton.click();
      exportButton.click();
      const during = {
        stops,
        record: root.querySelector("#editor-replay-record").disabled,
        export: exportButton.disabled,
        import: root.querySelector("#editor-replay-import").disabled,
      };
      release();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return {
        during,
        settled: {
          stops,
          record: root.querySelector("#editor-replay-record").disabled,
          export: exportButton.disabled,
          import: root.querySelector("#editor-replay-import").disabled,
        },
      };
    }),
    {
      during: { stops: 1, record: true, export: true, import: true },
      settled: { stops: 1, record: false, export: true, import: false },
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("replay-arming-fence");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><button id="editor-replay-record"></button>
        <button id="editor-replay-export"></button><button id="editor-replay-import"></button>
        <input id="editor-replay-file" type="file"><p id="editor-replay-status"></p></section></main>`;
      let release;
      let started;
      let starts = 0;
      let imports = 0;
      const pending = new Promise((resolve) => { release = resolve; });
      const startPending = new Promise((resolve) => { started = resolve; });
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(
        {},
        { profile: "emuEe", sources: [] },
        { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) },
        [],
        {
          async start() { starts += 1; started(); await pending; },
          async stopAndExport() {},
          async importAndReplay() { imports += 1; },
          async exportRecent() {}, async exportDiagnostics() {},
          recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
        },
      );
      root.querySelector("#editor-replay-record").click();
      await startPending;
      const transfer = new DataTransfer();
      transfer.items.add(new File([Uint8Array.of(1)], "overlap.brera-replay"));
      const input = root.querySelector("#editor-replay-file");
      input.files = transfer.files;
      input.dispatchEvent(new Event("change"));
      await Promise.resolve();
      const during = {
        starts,
        imports,
        record: root.querySelector("#editor-replay-record").disabled,
        export: root.querySelector("#editor-replay-export").disabled,
        import: root.querySelector("#editor-replay-import").disabled,
      };
      release();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return {
        during,
        settled: {
          record: root.querySelector("#editor-replay-record").disabled,
          export: root.querySelector("#editor-replay-export").disabled,
          import: root.querySelector("#editor-replay-import").disabled,
        },
      };
    }),
    {
      during: { starts: 1, imports: 0, record: true, export: true, import: true },
      settled: { record: true, export: false, import: false },
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("attachment-source-controls");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel" hidden><p id="editor-status"></p>
        <select id="editor-stack-frame"></select><input id="editor-raw-source" type="checkbox">
        <textarea id="editor-source"></textarea><pre id="editor-source-lines"></pre>
        <p id="editor-scene-meta"></p><button id="editor-source-save"></button>
        </section></main>`;
      let releaseValidation;
      let validationStarted;
      const started = new Promise((resolve) => { validationStarted = resolve; });
      const validation = new Promise((resolve) => { releaseValidation = resolve; });
      const inspect = async () => ({
        variables: new Map(),
        frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
        sources: ["ERB/EDIT.ERB"],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      });
      const runtime = new BreraEditorTest.RuntimeSession({ workerSource: "void 0" });
      runtime.inspect = inspect;
      const bundle = {
        profile: "emuEe",
        sources: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }],
      };
      const workspace = {
        raw: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }],
        rawIndexes: [0],
        targets: [{
          label: "Project · test",
          writable: true,
          async validate() {
            validationStarted();
            await validation;
          },
          async write() {},
        }],
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      };
      const replay = { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(runtime, bundle, workspace, [], replay);
      await editor.open();
      root.querySelector("#editor-raw-source").checked = true;
      root.querySelector("#editor-raw-source").dispatchEvent(new Event("change"));
      root.querySelector("#editor-source").value = "edit";
      root.querySelector("#editor-source").dispatchEvent(new Event("input"));
      root.querySelector("#editor-source-save").click();
      await started;
      const during = {
        stack: root.querySelector("#editor-stack-frame").disabled,
        raw: root.querySelector("#editor-raw-source").disabled,
      };
      editor.detach();
      editor.attach(runtime, bundle, workspace, [], replay);
      await editor.open();
      const attached = {
        stack: root.querySelector("#editor-stack-frame").disabled,
        raw: root.querySelector("#editor-raw-source").disabled,
      };
      releaseValidation();
      await new Promise((resolve) => setTimeout(resolve, 0));
      await runtime.dispose();
      return {
        during,
        attached,
        settled: {
          stack: root.querySelector("#editor-stack-frame").disabled,
          raw: root.querySelector("#editor-raw-source").disabled,
        },
      };
    }),
    {
      during: { stack: true, raw: true },
      attached: { stack: false, raw: false },
      settled: { stack: false, raw: false },
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("blocked-source-save");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><p id="editor-status"></p>
        <select id="editor-stack-frame"></select><input id="editor-raw-source" type="checkbox">
        <textarea id="editor-source"></textarea><pre id="editor-source-lines"></pre>
        <p id="editor-scene-meta"></p><button id="editor-source-save"></button>
        <button id="editor-replay-record"></button><button id="editor-replay-export"></button>
        <button id="editor-replay-import"></button></section></main>`;
      let releaseValidation;
      let validationStarted;
      const started = new Promise((resolve) => { validationStarted = resolve; });
      const validation = new Promise((resolve) => { releaseValidation = resolve; });
      let rejectValidation;
      let rejectionStarted;
      const rejected = new Promise((resolve) => { rejectionStarted = resolve; });
      const inspect = async () => ({
        variables: new Map(),
        frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
        sources: ["ERB/EDIT.ERB"],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      });
      const runtime = new BreraEditorTest.RuntimeSession({ workerSource: "void 0" });
      runtime.inspect = inspect;
      const bundle = {
        profile: "emuEe",
        sources: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }],
      };
      const workspace = {
        raw: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }],
        rawIndexes: [0],
        targets: [{
          label: "Project · test",
          writable: true,
          async validate() {
            if (!this.validationCount) {
              this.validationCount = 1;
              validationStarted();
              await validation;
              return;
            }
            rejectionStarted();
            await new Promise((resolve, reject) => { rejectValidation = reject; });
          },
          async write() {},
        }],
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      };
      const replay = {
        async start() {}, async stopAndExport() {}, async importAndReplay() {},
        async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(runtime, bundle, workspace, [], replay);
      await editor.open();
      root.querySelector("#editor-raw-source").checked = true;
      root.querySelector("#editor-raw-source").dispatchEvent(new Event("change"));
      root.querySelector("#editor-source").value = "edit";
      root.querySelector("#editor-source").dispatchEvent(new Event("input"));
      root.querySelector("#editor-source-save").click();
      await started;
      editor.setInteractionBlocked(true);
      const blocked = {
        stack: root.querySelector("#editor-stack-frame").disabled,
        raw: root.querySelector("#editor-raw-source").disabled,
        save: root.querySelector("#editor-source-save").disabled,
        replay: root.querySelector("#editor-replay-record").disabled,
      };
      releaseValidation();
      await new Promise((resolve) => setTimeout(resolve, 0));
      const afterCompletion = {
        stack: root.querySelector("#editor-stack-frame").disabled,
        raw: root.querySelector("#editor-raw-source").disabled,
        save: root.querySelector("#editor-source-save").disabled,
        replay: root.querySelector("#editor-replay-record").disabled,
      };
      editor.setInteractionBlocked(false);
      root.querySelector("#editor-source-save").click();
      await rejected;
      editor.setInteractionBlocked(true);
      rejectValidation(new Error("stale validation"));
      await new Promise((resolve) => setTimeout(resolve, 0));
      const errorBlocked = {
        stack: root.querySelector("#editor-stack-frame").disabled,
        raw: root.querySelector("#editor-raw-source").disabled,
        save: root.querySelector("#editor-source-save").disabled,
        status: root.querySelector("#editor-status").textContent,
      };
      editor.setInteractionBlocked(false);
      await runtime.dispose();
      return {
        blocked,
        afterCompletion,
        restored: {
          stack: root.querySelector("#editor-stack-frame").disabled,
          raw: root.querySelector("#editor-raw-source").disabled,
          save: root.querySelector("#editor-source-save").disabled,
          replay: root.querySelector("#editor-replay-record").disabled,
        },
        errorBlocked,
        restoredAfterError: {
          stack: root.querySelector("#editor-stack-frame").disabled,
          raw: root.querySelector("#editor-raw-source").disabled,
          save: root.querySelector("#editor-source-save").disabled,
        },
      };
    }),
    {
      blocked: { stack: true, raw: true, save: true, replay: true },
      afterCompletion: { stack: true, raw: true, save: true, replay: true },
      restored: { stack: false, raw: false, save: false, replay: false },
      errorBlocked: {
        stack: true,
        raw: true,
        save: true,
        status: "Validating source write…",
      },
      restoredAfterError: { stack: false, raw: false, save: false },
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("attachment-dom");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel" hidden><p id="editor-status"></p>
        <div id="editor-var-list"></div><select id="editor-stack-frame"></select>
        <input id="editor-raw-source" type="checkbox"><textarea id="editor-source"></textarea>
        <pre id="editor-source-lines"></pre><p id="editor-scene-meta"></p>
        <div id="editor-diagnostics-list"></div><div id="editor-repl-output">old repl</div>
        </section></main>`;
      const inspection = (name) => ({
        variables: new Map([[name, { type: "string", value: name }]]),
        frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
        sources: [`ERB/${name}.ERB`],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      });
      const workspace = { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) };
      const replay = { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach(
        { inspect: async () => inspection("SECRET") },
        { profile: "emuEe", sources: [{ path: "ERB/SECRET.ERB", text: "secret source", layer: 0 }] },
        workspace,
        [],
        replay,
      );
      await editor.open();
      let resolveNext;
      editor.detach();
      editor.attach(
        { inspect: () => new Promise((resolve) => { resolveNext = resolve; }) },
        { profile: "emuEe", sources: [{ path: "ERB/NEXT.ERB", text: "next source", layer: 0 }] },
        workspace,
        [],
        replay,
      );
      const opening = editor.open();
      await Promise.resolve();
      const during = {
        variables: root.querySelector("#editor-var-list").textContent,
        source: root.querySelector("#editor-source").value,
        diagnostics: root.querySelector("#editor-diagnostics-list").textContent,
        repl: root.querySelector("#editor-repl-output").textContent,
      };
      resolveNext(inspection("NEXT"));
      await opening;
      return { during, final: root.querySelector("#editor-var-list").textContent };
    }),
    {
      during: { variables: "", source: "", diagnostics: "", repl: "" },
      final: "NEXT",
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("attachment-source-queue");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><p id="editor-status"></p>
        <select id="editor-stack-frame"></select><input id="editor-raw-source" type="checkbox">
        <textarea id="editor-source"></textarea><pre id="editor-source-lines"></pre>
        <p id="editor-scene-meta"></p><button id="editor-source-save"></button>
        </section></main>`;
      const inspect = async () => ({
        variables: new Map(),
        frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
        sources: ["ERB/EDIT.ERB"],
        approximations: [],
        compileStats: null,
        skippedFunctions: [],
        execution: { functions: [], builtins: [], specialCapabilities: [] },
      });
      const bundle = { profile: "emuEe", sources: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }] };
      let validations = 0;
      const workspace = {
        raw: [{ path: "ERB/EDIT.ERB", text: "old", layer: 0 }],
        rawIndexes: [0],
        targets: [{
          label: "Project · test",
          writable: true,
          async validate() { validations += 1; },
          async write() {},
        }],
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      };
      const replay = { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      const oldRuntime = { inspect };
      const newRuntime = { inspect };
      editor.attach(oldRuntime, bundle, workspace, [], replay);
      await editor.open();
      root.querySelector("#editor-raw-source").checked = true;
      root.querySelector("#editor-raw-source").dispatchEvent(new Event("change"));
      root.querySelector("#editor-source").value = "old edit";
      root.querySelector("#editor-source").dispatchEvent(new Event("input"));
      let release;
      const events = [];
      const blocked = BreraEditorTest.coordinateSessionOperation(oldRuntime,
        () => new Promise((resolve) => {
          events.push("old:start");
          release = () => {
            events.push("old:end");
            resolve();
          };
        }),
      );
      await Promise.resolve();
      root.querySelector("#editor-source-save").click();
      editor.detach();
      editor.attach(newRuntime, bundle, workspace, [], replay);
      await editor.open();
      root.querySelector("#editor-raw-source").checked = true;
      root.querySelector("#editor-raw-source").dispatchEvent(new Event("change"));
      await BreraEditorTest.coordinateSessionOperation(newRuntime, async () => {
        events.push("new:before-old-release");
      });
      const beforeRelease = [...events];
      release();
      await blocked;
      await new Promise((resolve) => setTimeout(resolve, 0));
      await BreraEditorTest.coordinateSessionOperation(newRuntime, async () => {
        events.push("new:after-old-completion");
      });
      return { validations, beforeRelease, complete: events };
    }),
    {
      validations: 0,
      beforeRelease: ["old:start", "new:before-old-release"],
      complete: [
        "old:start",
        "new:before-old-release",
        "old:end",
        "new:after-old-completion",
      ],
    },
  );
  assert.deepEqual(
    await page.evaluate(async () => {
      const root = document.implementation.createHTMLDocument("replay-fence");
      root.body.innerHTML = `<main class="app"><button id="open-editor"></button>
        <section id="editor-panel"><input id="editor-replay-file" type="file">
        <p id="editor-replay-status"></p></section></main>`;
      let release;
      let imports = 0;
      const pending = new Promise((resolve) => { release = resolve; });
      const actions = {
        async start() {},
        async stopAndExport() {},
        async importAndReplay() { imports += 1; await pending; },
        async exportRecent() {},
        async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; },
        cancel() {},
      };
      const workspace = { raw: [], targets: [], build: () => ({ profile: "emuEe", sources: [] }) };
      const editor = new BreraEditorTest.RuntimeEditor(root);
      editor.attach({}, { profile: "emuEe", sources: [] }, workspace, [], actions);
      const input = root.querySelector("#editor-replay-file");
      const transfer = new DataTransfer();
      transfer.items.add(new File([Uint8Array.of(1)], "old.brera-replay"));
      input.files = transfer.files;
      input.dispatchEvent(new Event("change"));
      const secondTransfer = new DataTransfer();
      secondTransfer.items.add(new File([Uint8Array.of(2)], "new.brera-replay"));
      input.files = secondTransfer.files;
      input.dispatchEvent(new Event("change"));
      await new Promise((resolve) => setTimeout(resolve, 0));
      const during = root.querySelector("#editor-replay-status").textContent;
      editor.attach({}, { profile: "emuEe", sources: [] }, workspace, [], {
        ...actions,
        async importAndReplay() {},
      });
      root.querySelector("#editor-replay-status").textContent = "new attachment";
      release();
      await new Promise((resolve) => setTimeout(resolve, 0));
      return {
        imports,
        reentrant: during,
        final: root.querySelector("#editor-replay-status").textContent,
      };
    }),
    {
      imports: 1,
      reentrant: "Replaying old.brera-replay…",
      final: "new attachment",
    },
  );

  const replPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await replPage.goto(new URL("../brera.html", import.meta.url).href);
  await replPage.addScriptTag({ path: script });
  await replPage.evaluate(async () => {
    const runtime = BreraEditorTest.createRuntimeController();
    await runtime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/REPL.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nVALUE = 21\nINPUT\nRETURN\n",
        },
      ],
    });
    globalThis.unstableMutationError = await BreraEditorTest.mutateRuntimeVariables(
      runtime,
      [["VALUE", { type: "int", value: 1n }]],
    ).then(() => "", (error) => error.message);
    await runtime.start();
    const editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(
      runtime,
      {
        profile: "emuEe",
        sources: [
          {
            path: "ERB/REPL.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nVALUE = 21\nINPUT\nRETURN\n",
          },
        ],
      },
      {
        raw: [],
        targets: [],
        build(raw) {
          return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) };
        },
      },
      [],
      { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {} },
    );
    await editor.open();
    globalThis.replRuntime = runtime;
    globalThis.replEditor = editor;
    globalThis.replBundle = {
      profile: "emuEe",
      sources: [{ path: "ERB/REPL.ERB", layer: 0, text: "@SYSTEM_TITLE\nVALUE = 21\nINPUT\nRETURN\n" }],
    };
    globalThis.replWorkspace = {
      raw: [],
      targets: [],
      build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
    };
    globalThis.replActions = { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {}, invalidate() { globalThis.replayInvalidations = (globalThis.replayInvalidations ?? 0) + 1; } };
  });
  assert.match(await replPage.evaluate(() => globalThis.unstableMutationError), /got ready/);
  await replPage.locator('[data-tab="repl"]').click();
  await replPage.evaluate(() => {
    const original = Worker.prototype.postMessage;
    globalThis.replPostMessage = original;
    Worker.prototype.postMessage = function (message, transfer) {
      const request = message?.packet instanceof ArrayBuffer
        ? BreraEditorTest.decodePacket(new Uint8Array(message.packet)).request
        : null;
      if (request?.type === "evaluate" && !globalThis.releaseReplEvaluation) {
        const worker = this;
        const onmessage = worker.onmessage;
        worker.onmessage = (event) => {
          if (event.data?.id !== message.id) {
            onmessage?.call(worker, event);
            return;
          }
          globalThis.releaseReplEvaluation = () => {
            worker.onmessage = onmessage;
            onmessage?.call(worker, event);
          };
        };
      }
      return original.call(this, message, transfer);
    };
  });
  await replPage.locator("#editor-repl-input").fill("VALUE");
  await replPage.locator("#editor-repl-run").click();
  await replPage.waitForFunction(() => typeof globalThis.releaseReplEvaluation === "function");
  assert.equal(await replPage.locator("#editor-repl-input").isDisabled(), true);
  assert.equal(await replPage.locator("#editor-repl-run").isDisabled(), true);
  await replPage.evaluate(async () => {
    replEditor.detach();
    replEditor.attach(replRuntime, replBundle, replWorkspace, [], replActions);
    await replEditor.open();
  });
  assert.equal(await replPage.locator("#editor-repl-input").isEnabled(), true);
  assert.equal(await replPage.locator("#editor-repl-run").isEnabled(), true);
  await replPage.evaluate(() => {
    releaseReplEvaluation();
    Worker.prototype.postMessage = replPostMessage;
  });
  await replPage.waitForTimeout(0);
  assert.equal(await replPage.locator("#editor-repl-input").isEnabled(), true);
  assert.equal(await replPage.locator("#editor-repl-run").isEnabled(), true);
  await replPage.locator('[data-tab="repl"]').click();
  await replPage.locator("#editor-repl-input").fill("VALUE * 2");
  await replPage.locator("#editor-repl-run").click();
  await replPage.waitForFunction(() =>
    document.querySelector("#editor-repl-output")?.textContent?.includes("42"),
  );
  assert.match(await replPage.locator("#editor-repl-output").textContent(), /> VALUE \* 2\n42/);
  await replPage.locator("#editor-repl-clear").click();
  assert.equal(await replPage.locator("#editor-repl-output").textContent(), "");
  await replPage.locator('[data-tab="vars"]').click();
  const valueField = replPage.locator(".editor-var-row").filter({ hasText: "VALUE" }).locator("input");
  await valueField.fill("84");
  assert.equal(await replPage.locator("#editor-vars-apply").isEnabled(), true);
  await replPage.locator("#editor-vars-apply").click();
  await replPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
  assert.equal(await valueField.inputValue(), "84");
  assert.equal(await replPage.evaluate(() => globalThis.replayInvalidations), 1);
  await replPage.locator('[data-tab="source"]').click();
  await replPage.locator("#editor-source").fill(
    "#NOT_A_REAL_DIRECTIVE\n@SYSTEM_TITLE\nINPUT\nRETURN\n",
  );
  await replPage.locator("#editor-source-save").click();
  await replPage.locator('[data-tab="diagnostics"]').click();
  await replPage.waitForFunction(() =>
    document.querySelectorAll(".editor-diagnostic-row").length > 0,
  );
  assert.ok(await replPage.locator(".editor-diagnostic-row").count() > 0);
  assert.doesNotMatch(
    await replPage.locator("#editor-diagnostics-list").textContent(),
    /No diagnostics/,
  );
  await replPage.evaluate(() => globalThis.replRuntime.dispose());
  await replPage.close();

  const debugPage = await browser.newPage({ viewport: { width: 1100, height: 760 } });
  await debugPage.goto(new URL("../brera.html", import.meta.url).href);
  await debugPage.addStyleTag({ path: "runtime/style.css" });
  await debugPage.addScriptTag({ path: script });
  await debugPage.evaluate(async () => {
    let editor;
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({
      onEvent(event) {
        events.push(event);
        editor?.handleEvent(event);
      },
    });
    const bundle = {
      profile: "emuEe",
      sources: [{ path: "ERB/DEBUG.ERB", layer: 0, text: "@SYSTEM_TITLE\nWHILE 1\nVALUE += 1\nINPUT\nWEND\n" }],
    };
    const workspace = {
      raw: [],
      targets: [],
      build(raw) { return { profile: "emuEe", sources: raw }; },
    };
    await runtime.load(bundle);
    editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(
      runtime,
      bundle,
      workspace,
      [],
      { async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {}, recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {}, busy() { return globalThis.debuggerReplayBusy === true; }, recording() { return globalThis.debuggerRecording === true; }, beginDebuggerChange() { globalThis.debuggerChanges = (globalThis.debuggerChanges ?? 0) + 1; return () => { globalThis.debuggerSettled = (globalThis.debuggerSettled ?? 0) + 1; }; } },
    );
    await editor.open();
    globalThis.debuggerTest = { runtime, events, editor, bundle, workspace };
  });
  await debugPage.locator('[data-tab="source"]').click();
  assert.equal(await debugPage.locator("#editor-source").evaluate((element) => getComputedStyle(element).whiteSpace), "pre");
  const debugSource = await debugPage.locator("#editor-source").inputValue();
  await debugPage.locator("#editor-source").fill(`\n${debugSource}`);
  assert.equal(await debugPage.locator("#editor-source-lines").getAttribute("aria-hidden"), "true");
  await debugPage.locator("#editor-source-lines").evaluate((element) => {
    element.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  });
  assert.doesNotMatch(await debugPage.locator("#editor-breakpoints").textContent(), /[●○]/);
  await debugPage.locator("#editor-source").fill(debugSource);
  await debugPage.waitForFunction(() => document.querySelector("#editor-source-lines")?.getAttribute("aria-hidden") === "false");
  await debugPage.locator("#editor-source").evaluate((element) => {
    const line = element.value.indexOf("\n") + 1;
    element.setSelectionRange(line, line);
  });
  await debugPage.locator("#editor-source-lines").focus();
  assert.equal(await debugPage.locator("#editor-source-lines").getAttribute("role"), "button");
  assert.equal(await debugPage.locator("#editor-source-lines").getAttribute("aria-hidden"), "false");
  assert.equal(
    await debugPage.locator("#editor-source-lines").getAttribute("aria-label"),
    "Add breakpoint at source line 2",
  );
  await debugPage.evaluate(() => { globalThis.debuggerRecording = true; });
  await debugPage.locator("#editor-source-lines").press("Enter");
  assert.doesNotMatch(await debugPage.locator("#editor-breakpoints").textContent(), /[●○]/);
  assert.match(await debugPage.locator("#editor-status").textContent(), /Stop replay recording/);
  await debugPage.evaluate(() => { globalThis.debuggerRecording = false; });
  await debugPage.locator("#editor-source-lines").press("Enter");
  await debugPage.waitForFunction(() => document.querySelector("#editor-breakpoints")?.textContent?.includes("●"));
  await debugPage.waitForFunction(() => globalThis.debuggerChanges === 1 && globalThis.debuggerSettled === 1);
  assert.equal(await debugPage.locator("#editor-source-lines").getAttribute("aria-pressed"), "true");
  await debugPage.locator('[data-tab="debugger"]').click();
  await debugPage.evaluate(async () => {
    globalThis.debuggerRecording = true;
    await globalThis.debuggerTest.editor.refresh();
  });
  assert.equal(await debugPage.locator('#editor-breakpoints input[placeholder="Condition"]').isDisabled(), true);
  assert.equal(await debugPage.locator('#editor-breakpoints input[type="checkbox"]').isDisabled(), true);
  assert.equal(await debugPage.locator('#editor-breakpoints button').isDisabled(), true);
  assert.equal(await debugPage.locator("#editor-debug-pause").isDisabled(), true);
  await debugPage.evaluate(async () => {
    globalThis.debuggerRecording = false;
    await globalThis.debuggerTest.editor.refresh();
  });
  const breakpointCondition = debugPage.locator('#editor-breakpoints input[placeholder="Condition"]');
  await debugPage.evaluate(() => {
    const original = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function(message, transfer) {
      if (message?.packet && BreraEditorTest.decodePacket(message.packet)?.request?.type === "debugConfigure") {
        globalThis.releaseBreakpoint = () => original.call(this, message, transfer);
        return;
      }
      return original.call(this, message, transfer);
    };
    globalThis.restoreBreakpointPost = () => { Worker.prototype.postMessage = original; };
  });
  const breakpointEnabled = debugPage.locator('#editor-breakpoints input[type="checkbox"]');
  await breakpointEnabled.uncheck();
  await debugPage.waitForFunction(() => typeof globalThis.releaseBreakpoint === "function");
  assert.match(await debugPage.locator("#editor-breakpoints [role=status]").textContent(), /Not applied.*unconditional/);
  await debugPage.evaluate(() => { globalThis.releaseBreakpoint(); globalThis.restoreBreakpointPost(); });
  await debugPage.waitForFunction(() => document.querySelector("#editor-breakpoints [role=status]")?.hidden);
  await breakpointEnabled.check();
  await debugPage.waitForFunction(() => document.querySelector("#editor-breakpoints [role=status]")?.hidden);
  await breakpointCondition.fill("VALUE > 3");
  const conditionStatus = debugPage.locator("#editor-breakpoints [role=status]");
  assert.match(await conditionStatus.textContent(), /Not applied.*unconditional/);
  await breakpointCondition.evaluate((input) => { globalThis.originalBreakpointCondition = input; });
  await debugPage.evaluate(() => globalThis.debuggerTest.editor.handleEvent({ type: "needInput" }));
  await debugPage.waitForTimeout(0);
  assert.equal(await breakpointCondition.inputValue(), "VALUE > 3");
  assert.equal(await breakpointCondition.evaluate((input) => input === globalThis.originalBreakpointCondition && document.activeElement === input), true);
  await debugPage.evaluate(async () => {
    const { editor, bundle, workspace } = globalThis.debuggerTest;
    await editor.acceptExternalReload(bundle, workspace, []);
  });
  assert.equal(await breakpointCondition.inputValue(), "VALUE > 3");
  assert.equal(await breakpointCondition.evaluate((input) => input === globalThis.originalBreakpointCondition && document.activeElement === input), true);
  assert.match(await conditionStatus.textContent(), /Not applied.*unconditional/);
  await breakpointCondition.press("Enter");
  await debugPage.waitForFunction(() => document.querySelector("#editor-breakpoints [role=status]")?.hidden);
  await breakpointCondition.fill("");
  await breakpointCondition.dispatchEvent("change");
  await debugPage.locator('[data-tab="vars"]').click();
  await debugPage.locator("#editor-var-filter").fill("VALUE");
  const variableField = debugPage.locator(".editor-var-row").filter({
    has: debugPage.locator(".editor-var-name", { hasText: /^VALUE$/ }),
  }).locator("input");
  const originalVariable = await variableField.inputValue();
  await variableField.fill("123");
  await variableField.evaluate((input) => {
    input.setSelectionRange(1, 2);
    globalThis.originalVariableField = input;
  });
  await debugPage.evaluate(async () => {
    globalThis.debuggerTest.editor.handleEvent({ type: "needInput" });
    await new Promise(resolve => setTimeout(resolve, 0));
    await globalThis.debuggerTest.editor.refresh();
  });
  assert.deepEqual(await variableField.evaluate(input => ({
    same: input === globalThis.originalVariableField,
    focused: document.activeElement === input,
    value: input.value,
    start: input.selectionStart,
    end: input.selectionEnd,
  })), { same: true, focused: true, value: "123", start: 1, end: 2 });
  await variableField.fill(originalVariable);
  await debugPage.locator('[data-tab="debugger"]').click();
  await debugPage.evaluate(async () => {
    const list = document.querySelector("#editor-var-list");
    let changes = 0;
    const observer = new MutationObserver(records => { changes += records.length; });
    observer.observe(list, { childList: true, subtree: true, characterData: true });
    await globalThis.debuggerTest.editor.refresh();
    await new Promise(resolve => setTimeout(resolve, 0));
    observer.disconnect();
    globalThis.hiddenPaneChanges = changes;
  });
  assert.equal(await debugPage.evaluate(() => globalThis.hiddenPaneChanges), 0);
  await debugPage.evaluate(async () => {
    const { editor } = globalThis.debuggerTest;
    editor.close();
    const list = document.querySelector("#editor-var-list");
    let changes = 0;
    const observer = new MutationObserver(records => { changes += records.length; });
    observer.observe(list, { childList: true, subtree: true, attributes: true, characterData: true });
    editor.handleEvent({ type: "needInput" });
    await new Promise(resolve => setTimeout(resolve, 0));
    observer.disconnect();
    globalThis.hiddenVariableChanges = changes;
    await editor.open();
  });
  assert.equal(await debugPage.evaluate(() => globalThis.hiddenVariableChanges), 0);
  await debugPage.locator('[data-tab="source"]').click();
  await debugPage.evaluate(async () => {
    const { runtime, editor, bundle, workspace } = globalThis.debuggerTest;
    const inserted = {
      ...bundle,
      sources: [
        { path: "ERB/AAA.ERB", layer: 0, text: "@DUMMY\nRETURN\n" },
        ...bundle.sources,
      ],
    };
    await runtime.load(inserted);
    await editor.acceptExternalReload(inserted, workspace, []);
  });
  assert.equal(await debugPage.locator("#editor-stack-frame").inputValue(), "source:1");
  assert.match(await debugPage.locator("#editor-breakpoints").textContent(), /1:2/);
  await debugPage.evaluate(async () => {
    const { runtime, editor, bundle, workspace } = globalThis.debuggerTest;
    await runtime.load(bundle);
    await editor.acceptExternalReload(bundle, workspace, []);
  });
  assert.equal(await debugPage.locator("#editor-stack-frame").inputValue(), "source:0");
  assert.match(await debugPage.locator("#editor-breakpoints").textContent(), /0:2/);
  const caseDraft = `${await debugPage.locator("#editor-source").inputValue()}; unsaved case draft\n`;
  await debugPage.locator("#editor-source").fill(caseDraft);
  await debugPage.evaluate(async () => {
    const { runtime, editor, bundle, workspace } = globalThis.debuggerTest;
    const renamed = { ...bundle, sources: bundle.sources.map(source => ({ ...source, path: source.path.toLowerCase() })) };
    await runtime.load(renamed);
    await editor.acceptExternalReload(renamed, workspace, []);
  });
  assert.equal(await debugPage.locator("#editor-source").inputValue(), caseDraft);
  assert.equal(await debugPage.locator("#editor-stack-frame").inputValue(), "source:0");
  assert.match(await debugPage.locator("#editor-breakpoints").textContent(), /0:2/);
  await debugPage.evaluate(async () => {
    const { runtime, editor, bundle, workspace } = globalThis.debuggerTest;
    await runtime.load(bundle);
    await editor.acceptExternalReload(bundle, workspace, []);
  });
  assert.equal(await debugPage.locator("#editor-source").inputValue(), caseDraft);
  await debugPage.evaluate(() => globalThis.debuggerTest.runtime.start());
  await debugPage.waitForFunction(() => document.querySelector("#editor-debug-status")?.textContent?.includes("breakpoint"));
  assert.equal(await debugPage.locator("#editor-source").isEditable(), false);
  assert.equal(await debugPage.locator("#editor-source-save").isDisabled(), true);
  await debugPage.locator('[data-tab="debugger"]').click();
  await debugPage.evaluate(() => {
    const original = Worker.prototype.postMessage;
    globalThis.watchPostMessage = original;
    Worker.prototype.postMessage = function (message, transfer) {
      const request = message?.packet instanceof ArrayBuffer
        ? BreraEditorTest.decodePacket(new Uint8Array(message.packet)).request
        : null;
      if (request?.type === "evaluate" && !globalThis.releaseWatchEvaluation) {
        const worker = this;
        const onmessage = worker.onmessage;
        worker.onmessage = (event) => {
          if (event.data?.id !== message.id) {
            onmessage?.call(worker, event);
            return;
          }
          globalThis.releaseWatchEvaluation = () => {
            worker.onmessage = onmessage;
            onmessage?.call(worker, event);
          };
        };
      }
      return original.call(this, message, transfer);
    };
  });
  await debugPage.locator("#editor-watch-input").fill("VALUE");
  await debugPage.locator("#editor-watch-input").evaluate((input) =>
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, isComposing: true })));
  assert.equal(await debugPage.locator("#editor-watch-input").inputValue(), "VALUE");
  assert.doesNotMatch(await debugPage.locator("#editor-watches").textContent(), /VALUE/);
  await debugPage.locator("#editor-watch-input").press("Enter");
  await debugPage.waitForFunction(() => typeof globalThis.releaseWatchEvaluation === "function");
  await debugPage.locator('[data-tab="vars"]').click();
  const debugValue = debugPage.locator(".editor-var-row").filter({ hasText: "VALUE" }).locator("input");
  await debugValue.fill("7");
  await debugPage.locator("#editor-vars-apply").click();
  await debugPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
  await debugPage.locator('[data-tab="debugger"]').click();
  assert.match(await debugPage.locator("#editor-watches").textContent(), /VALUE\s*7/);
  await debugPage.evaluate(() => {
    releaseWatchEvaluation();
    Worker.prototype.postMessage = watchPostMessage;
  });
  await debugPage.waitForTimeout(0);
  assert.match(await debugPage.locator("#editor-watches").textContent(), /VALUE\s*7/);
  await debugPage.evaluate(async () => {
    globalThis.debuggerReplayBusy = true;
    await globalThis.debuggerTest.editor.refresh();
  });
  assert.equal(await debugPage.locator("#editor-debug-into").isDisabled(), true);
  await debugPage.evaluate(async () => {
    globalThis.debuggerReplayBusy = false;
    await globalThis.debuggerTest.editor.refresh();
  });
  await debugPage.locator("#editor-debug-into").click();
  await debugPage.waitForFunction(() => document.querySelector("#editor-debug-status")?.textContent?.includes("step"));
  await debugPage.locator("#editor-debug-continue").click();
  await debugPage.waitForFunction(() => globalThis.debuggerTest.events.some(({ type }) => type === "needInput"));
  await debugPage.evaluate(async () => {
    const { runtime } = globalThis.debuggerTest;
    const snapshot = await BreraEditorTest.snapshotRuntime(runtime);
    await BreraEditorTest.restoreRuntime(runtime, snapshot);
    await runtime.submitInput("0");
  });
  await debugPage.waitForFunction(() => globalThis.debuggerTest.events.filter(({ type }) => type === "debugPause").length >= 3);
  await debugPage.evaluate(() => globalThis.debuggerTest.runtime.dispose());
  await debugPage.close();

  for (const shouldFail of [false, true]) {
    const sourcePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
    await sourcePage.goto(new URL("../brera.html", import.meta.url).href);
    await sourcePage.addScriptTag({ path: script });
    await sourcePage.evaluate(async (failWrite) => {
      const events = [];
      const runtime = BreraEditorTest.createRuntimeController({
        onEvent(event) {
          events.push(event);
        },
      });
      const original = "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n";
      const bundle = {
        profile: "emuEe",
        sources: [{ path: "ERB/EDIT.ERB", layer: 10, text: original }],
      };
      await runtime.load(bundle);
      await runtime.start();
      const writes = [];
      const reloadCalls = [];
      const editor = new BreraEditorTest.RuntimeEditor();
      const workspace = {
        raw: bundle.sources.map((source) => ({ ...source, layer: 0 })),
        rawIndexes: [0],
        targets: [
          {
            label: "Extension · local",
            writable: true,
            async write(text) {
              if (failWrite) throw new Error("disk write failed");
              writes.push(text);
            },
          },
        ],
        build(raw) {
          return {
            profile: "emuEe",
            sources: raw.map((source) => ({ ...source, layer: 10 })),
          };
        },
      };
      const replay = {
        async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
        sourceReloadBusy(busy) { reloadCalls.push(`busy:${busy}`); },
        async sourceReloaded(next) { reloadCalls.push(`reloaded:${next.sources[0]?.text.includes("new")}`); },
      };
      editor.attach(
        runtime,
        bundle,
        workspace,
        [],
        replay,
      );
      await editor.open();
      globalThis.sourceEditorTest = { runtime, events, writes, reloadCalls, editor, bundle, workspace, replay };
    }, shouldFail);
    await sourcePage.locator('[data-tab="source"]').click();
    await sourcePage.locator("#editor-raw-source").check();
    assert.equal(await sourcePage.locator("#editor-source").isEditable(), true);
    assert.equal(await sourcePage.locator("#editor-source-save").textContent(), "Save to source");
    if (!shouldFail) {
      await sourcePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL draft\nRETURN\n");
      await sourcePage.evaluate(async () => {
        const { editor, workspace } = globalThis.sourceEditorTest;
        const raw = [{ path: "erb/edit.erb", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nPRINTL external\nRETURN\n" }];
        await editor.acceptExternalReload(
          { profile: "emuEe", sources: raw.map((source) => ({ ...source, layer: 10 })) },
          { ...workspace, raw },
          [],
        );
      });
      assert.match(await sourcePage.locator("#editor-source").inputValue(), /PRINTL draft/);
      assert.match(await sourcePage.locator("#editor-scene-meta").textContent(), /source changed externally/);
      await sourcePage.locator("#editor-source-save").click();
      await sourcePage.waitForFunction(() =>
        document.querySelector("#editor-status")?.textContent?.includes("Source changed externally"),
      );
      assert.equal(await sourcePage.evaluate(() => globalThis.sourceEditorTest.writes.length), 0);
      await sourcePage.evaluate(async () => {
        const { editor, runtime, bundle, workspace, replay } = globalThis.sourceEditorTest;
        editor.attach(runtime, bundle, workspace, [], replay);
        await editor.open();
      });
      await sourcePage.locator('[data-tab="source"]').click();
      await sourcePage.locator("#editor-raw-source").check();
    }
    await sourcePage
      .locator("#editor-source")
      .fill("@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n");
    await sourcePage.locator("#editor-source-save").click();
    await sourcePage.waitForFunction(
      (failed) => {
        const status = document.querySelector("#editor-status")?.textContent ?? "";
        return failed ? status.includes("disk write failed") : status.includes("Saved to Extension");
      },
      shouldFail,
    );
    const result = await sourcePage.evaluate(async () => {
      const { runtime, events, writes, reloadCalls } = globalThis.sourceEditorTest;
      await runtime.submitInput("0");
      await new Promise((resolve) => setTimeout(resolve, 20));
      const output = events
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .filter(({ op }) => op === "text")
        .map(({ text }) => text)
        .join("");
      runtime.dispose();
      return { output, writes, reloadCalls };
    });
    assert.equal(result.output, shouldFail ? "old" : "new");
    assert.equal(result.writes.length, shouldFail ? 0 : 1);
    assert.deepEqual(
      result.reloadCalls,
      shouldFail ? ["busy:true", "busy:false"] : ["busy:true", "reloaded:true", "busy:false"],
    );
    await sourcePage.close();
  }

  const postCommitFailurePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await postCommitFailurePage.goto(new URL("../brera.html", import.meta.url).href);
  await postCommitFailurePage.addScriptTag({ path: script });
  await postCommitFailurePage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
    const original = "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n";
    const bundle = { profile: "emuEe", sources: [{ path: "ERB/EDIT.ERB", layer: 10, text: original }] };
    await runtime.load(bundle);
    await runtime.start();
    const writes = [];
    const replayCalls = [];
    let identityReady = true;
    let recording = true;
    const raw = [{ path: "ERB/EDIT.ERB", layer: 0, text: original }];
    const reader = {
      length: 1,
      metadata: [{ path: raw[0].path, layer: raw[0].layer }],
      async read() { return { ...raw[0] }; },
      async readAll() { return raw.map((source) => ({ ...source })); },
      async close() {},
      async delete() {},
    };
    const workspace = {
      raw,
      rawMetadata: reader.metadata,
      rawReader: reader,
      rawIndexes: [0],
      targets: [{
        label: "Project · test",
        writable: true,
        async write(text) { writes.push(text); },
      }],
      build(nextRaw) {
        return { profile: "emuEe", sources: nextRaw.map((source) => ({ ...source, layer: 10 })) };
      },
    };
    const editor = new BreraEditorTest.RuntimeEditor();
    const replay = {
      async start() {}, async stopAndExport() {}, async importAndReplay() {},
      async exportRecent() {}, async exportDiagnostics() {},
      recentStatus() { return { steps: 1, bytes: 4 }; },
      cancel() { replayCalls.push("cancel"); },
      recording() { return recording; },
      ready() { return identityReady; },
      sourceWritten() {
        replayCalls.push("written");
        identityReady = false;
        recording = false;
      },
      async sourceReloaded() {
        throw new Error("fingerprint unavailable");
      },
      sourceReloadBusy(value) { replayCalls.push(`busy:${value}`); },
    };
    editor.attach(runtime, bundle, workspace, [], replay);
    await editor.open();
    globalThis.postCommitFailureTest = { editor, runtime, events, writes, replayCalls };
  });
  await postCommitFailurePage.locator('[data-tab="source"]').click();
  await postCommitFailurePage.locator("#editor-raw-source").check();
  await postCommitFailurePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n");
  await postCommitFailurePage.locator("#editor-source-save").click();
  await postCommitFailurePage.waitForFunction(() =>
    document.querySelector("#editor-status")?.textContent?.includes("replay identity refresh failed"),
  );
  assert.deepEqual(
    await postCommitFailurePage.evaluate(() => ({
      status: document.querySelector("#editor-status")?.textContent,
      recordDisabled: document.querySelector("#editor-replay-record")?.disabled,
      writes: globalThis.postCommitFailureTest.writes,
      replayCalls: globalThis.postCommitFailureTest.replayCalls,
    })),
    {
      status: "Saved to Project · test, but replay identity refresh failed: fingerprint unavailable. Refresh the project before replaying.",
      recordDisabled: true,
      writes: ["@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n"],
      replayCalls: ["busy:true", "written", "busy:false"],
    },
  );
  const postCommitResult = await postCommitFailurePage.evaluate(async () => {
    const { runtime, events } = globalThis.postCommitFailureTest;
    await runtime.submitInput("0");
    await new Promise((resolve) => setTimeout(resolve, 20));
    const output = events
      .filter(({ type }) => type === "outputBatch")
      .flatMap(({ ops }) => ops)
      .filter(({ op }) => op === "text")
      .map(({ text }) => text)
      .join("");
    runtime.dispose();
    return output;
  });
  assert.equal(postCommitResult, "new");
  await postCommitFailurePage.close();

  for (const [nested, detached] of [[false, false], [true, false], [false, true]]) {
    const uncertainPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
    await uncertainPage.goto(new URL("../brera.html", import.meta.url).href);
    await uncertainPage.addScriptTag({ path: script });
    await uncertainPage.evaluate(async (nested) => {
      const runtime = BreraEditorTest.createRuntimeController();
      const original = "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n";
      const bundle = { profile: "emuEe", sources: [{ path: "ERB/EDIT.ERB", layer: 0, text: original }] };
      await runtime.load(bundle);
      await runtime.start();
      let release;
      let started;
      const gate = new Promise((resolve) => { release = resolve; });
      const entered = new Promise((resolve) => { started = resolve; });
      const workspace = {
        raw: bundle.sources.map((source) => ({ ...source })),
        rawIndexes: [0],
        targets: [{ label: "Project · test", writable: true, async write() {
          started();
          await gate;
          const error = new Error("Source write may have committed; verify it.");
          error.name = "SourceWriteUncertainError";
          throw nested ? new AggregateError([error], "rollback failed") : error;
        } }],
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      };
      const calls = [];
      const replay = {
        async start() {}, async stopAndExport() {}, async importAndReplay() {},
        async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
        sourceReloadBusy(value) { calls.push(`busy:${value}`); },
        sourceWriteUncertain(message) { calls.push(message); },
      };
      const editor = new BreraEditorTest.RuntimeEditor();
      editor.attach(runtime, bundle, workspace, [], replay);
      await editor.open();
      globalThis.uncertainSourceTest = { editor, runtime, entered, release, calls };
    }, nested);
    await uncertainPage.locator('[data-tab="source"]').click();
    await uncertainPage.locator("#editor-raw-source").check();
    await uncertainPage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n");
    await uncertainPage.locator("#editor-source-save").click();
    await uncertainPage.evaluate(() => globalThis.uncertainSourceTest.entered);
    if (detached) await uncertainPage.evaluate(() => globalThis.uncertainSourceTest.editor.detach());
    else await uncertainPage.locator("#close-editor").click();
    await uncertainPage.evaluate(() => globalThis.uncertainSourceTest.release());
    await uncertainPage.waitForFunction((count) => globalThis.uncertainSourceTest.calls.length === count, detached ? 2 : 3);
    assert.deepEqual(await uncertainPage.evaluate(() => globalThis.uncertainSourceTest.calls), detached
      ? ["busy:true", "Source write may have committed; verify it."]
      : ["busy:true", "busy:false", "Source write may have committed; verify it."]);
    await uncertainPage.evaluate(() => globalThis.uncertainSourceTest.runtime.dispose());
    await uncertainPage.close();
  }

  const sourceWriteGatePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await sourceWriteGatePage.goto(new URL("../brera.html", import.meta.url).href);
  await sourceWriteGatePage.addScriptTag({ path: script });
  await sourceWriteGatePage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({
      onEvent(event) {
        events.push(event);
      },
    });
    const original = "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n";
    const bundle = {
      profile: "emuEe",
      sources: [{ path: "ERB/EDIT.ERB", layer: 10, text: original }],
    };
    await runtime.load(bundle);
    await runtime.start();
    const writes = [];
    let releaseValidation;
    let validationStarted;
    const validationGate = new Promise((resolve) => { releaseValidation = resolve; });
    const validating = new Promise((resolve) => { validationStarted = resolve; });
    let releaseWrite;
    let writeStarted;
    const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
    const started = new Promise((resolve) => { writeStarted = resolve; });
    const editor = new BreraEditorTest.RuntimeEditor();
    const workspace = {
      raw: [{ path: "ERB/EDIT.ERB", layer: 0, text: original }],
      rawIndexes: [0],
      targets: [{
        label: "Project · test",
        writable: true,
        async validate() {
          validationStarted();
          await validationGate;
        },
        async write(text, signal) {
          writeStarted();
          await writeGate;
          signal?.throwIfAborted();
          writes.push(text);
        },
      }],
      build(raw) {
        return {
          profile: "emuEe",
          sources: raw.map((source) => ({ ...source, layer: 10 })),
        };
      },
    };
    editor.attach(
      runtime,
      bundle,
      workspace,
      [],
      {
        async start() {}, async stopAndExport() {}, async importAndReplay() {},
        async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      },
    );
    await editor.open();
    globalThis.sourceWriteGateTest = {
      editor, runtime, events, writes, validating, releaseValidation, started, releaseWrite,
    };
  });
  await sourceWriteGatePage.locator('[data-tab="source"]').click();
  await sourceWriteGatePage.locator("#editor-raw-source").check();
  await sourceWriteGatePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n");
  await sourceWriteGatePage.locator("#editor-source-save").click();
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.validating);
  assert.deepEqual(
    await sourceWriteGatePage.evaluate(() => ({
      sourceEditable: !document.querySelector("#editor-source").readOnly,
      selectorDisabled: document.querySelector("#editor-stack-frame").disabled,
      rawDisabled: document.querySelector("#editor-raw-source").disabled,
      saveDisabled: document.querySelector("#editor-source-save").disabled,
    })),
    { sourceEditable: false, selectorDisabled: true, rawDisabled: true, saveDisabled: true },
  );
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.releaseValidation());
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.started);
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.editor.setInteractionBlocked(true));
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.releaseWrite());
  await sourceWriteGatePage.evaluate(() =>
    BreraEditorTest.coordinateSessionOperation(globalThis.sourceWriteGateTest.runtime, async () => {}),
  );
  assert.deepEqual(
    await sourceWriteGatePage.evaluate(() => ({
      writes: globalThis.sourceWriteGateTest.writes,
      stack: document.querySelector("#editor-stack-frame").disabled,
      raw: document.querySelector("#editor-raw-source").disabled,
      save: document.querySelector("#editor-source-save").disabled,
    })),
    { writes: [], stack: true, raw: true, save: true },
  );
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.editor.setInteractionBlocked(false));
  await sourceWriteGatePage.waitForFunction(() =>
    ["#editor-stack-frame", "#editor-raw-source", "#editor-source-save"].every((selector) =>
      document.querySelector(selector)?.disabled === false,
    ),
  );
  assert.deepEqual(
    await sourceWriteGatePage.evaluate(() => ({
      stack: document.querySelector("#editor-stack-frame").disabled,
      raw: document.querySelector("#editor-raw-source").disabled,
      save: document.querySelector("#editor-source-save").disabled,
    })),
    { stack: false, raw: false, save: false },
  );
  await sourceWriteGatePage.evaluate(() => globalThis.sourceWriteGateTest.runtime.dispose());
  await sourceWriteGatePage.close();

  const rawOnlyPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await rawOnlyPage.goto(new URL("../brera.html", import.meta.url).href);
  await rawOnlyPage.addScriptTag({ path: script });
  await rawOnlyPage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({
      onEvent(event) {
        events.push(event);
      },
    });
    const original = "@SYSTEM_TITLE\nINPUT\nPRINTL old\nRETURN\n";
    const bundle = {
      profile: "emuEe",
      sources: [{ path: "ERB/EDIT.ERB", layer: 10, text: original }],
    };
    await runtime.load(bundle);
    await runtime.start();
    const writes = [];
    let readerClosed = 0;
    const rawValues = [
      { path: "ERB/EDIT.ERB", layer: 0, text: original },
      { path: "HOTKEY.ERB", layer: -1, text: 'PATCH("old", "old")\n@HOTKEY(KEY)\nRETURN -1\n' },
    ];
    const editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(
      runtime,
      bundle,
      {
        rawMetadata: rawValues.map(({ path, layer }) => ({ path, layer })),
        rawReader: {
          length: rawValues.length,
          metadata: rawValues.map(({ path, layer }) => ({ path, layer })),
          async read(index) { return { ...rawValues[index] }; },
          async readAll() { return rawValues.map((source) => ({ ...source })); },
          async close() { readerClosed += 1; throw new Error("close failed"); },
          async delete() {},
        },
        rawIndexes: [0],
        rawOnlyIndexes: [1],
        targets: [
          { label: "Project · local", writable: true, async write() {} },
          {
            label: "Extension · local",
            writable: true,
            async write(text) {
              writes.push(text);
            },
          },
        ],
        build(raw) {
          return {
            profile: "emuEe",
            sources: [{
              path: "ERB/EDIT.ERB",
              layer: 10,
              text: raw[1]?.text.includes('"new"')
                ? "@SYSTEM_TITLE\nINPUT\nPRINTL new\nRETURN\n"
                : original,
            }],
          };
        },
      },
      [],
      {
        async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      },
    );
    await editor.open();
    globalThis.rawOnlyEditorTest = { editor, runtime, events, writes, readerClosed: () => readerClosed };
  });
  await rawOnlyPage.locator('[data-tab="source"]').click();
  await rawOnlyPage.locator("#editor-stack-frame").selectOption("raw:1");
  assert.match(await rawOnlyPage.locator("#editor-source").inputValue(), /^PATCH/m);
  assert.equal(await rawOnlyPage.locator("#editor-source").isEditable(), true);
  assert.equal(await rawOnlyPage.locator("#editor-source-save").textContent(), "Save to source");
  await rawOnlyPage.locator("#editor-source").fill('PATCH("old", "new")\n@HOTKEY(KEY)\nRETURN -1\n');
  await rawOnlyPage.locator("#editor-source-save").click();
  await rawOnlyPage.waitForFunction(() =>
    (document.querySelector("#editor-status")?.textContent ?? "").includes("Saved to Extension"),
  );
  const rawOnlyResult = await rawOnlyPage.evaluate(async () => {
    const { runtime, events, writes } = globalThis.rawOnlyEditorTest;
    await runtime.submitInput("0");
    await new Promise((resolve) => setTimeout(resolve, 20));
    const output = events
      .filter(({ type }) => type === "outputBatch")
      .flatMap(({ ops }) => ops)
      .filter(({ op }) => op === "text")
      .map(({ text }) => text)
      .join("");
    runtime.dispose();
    return { output, writes };
  });
  assert.equal(rawOnlyResult.output, "new");
  assert.deepEqual(rawOnlyResult.writes, ['PATCH("old", "new")\n@HOTKEY(KEY)\nRETURN -1\n']);
  assert.ok(await rawOnlyPage.evaluate(() => globalThis.rawOnlyEditorTest.readerClosed() >= 1));
  await rawOnlyPage.evaluate(async () => {
    globalThis.rawOnlyEditorTest.editor.detach();
    const values = [
      { path: "ERB/A.ERB", layer: 0, text: "A" },
      { path: "ERB/B.ERB", layer: 0, text: "B" },
      { path: "ERB/FEATURE_T.ERB", layer: 0, text: "FEATURE_T" },
    ];
    let resolveA;
    let readsA = 0;
    const runtime = {
      async inspect() {
        return {
          variables: new Map(),
          frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
          sources: values.slice(0, 2).map(({ path }) => path),
          approximations: [],
          compileStats: null,
          skippedFunctions: [],
          execution: { functions: [], builtins: [], specialCapabilities: [] },
        };
      },
    };
    const reader = {
      length: values.length,
      metadata: values.map(({ path, layer }) => ({ path, layer })),
      read(index) {
        if (index === 0 && ++readsA === 2) return new Promise((resolve) => { resolveA = resolve; });
        return Promise.resolve({ ...values[index] });
      },
      readAll() { return Promise.resolve(values.map((source) => ({ ...source }))); },
      async close() {},
      async delete() {},
    };
    const editor = new BreraEditorTest.RuntimeEditor(document);
    editor.attach(
      runtime,
      { profile: "emuEe", sources: values.map((source) => ({ ...source })) },
      {
        rawMetadata: reader.metadata,
        rawReader: reader,
        rawIndexes: [0, 1, 2],
        rawOnlyIndexes: [0, 1],
        targets: values.map(() => ({ label: "Project · test", writable: true, async write() {} })),
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      },
      [],
      {
        async start() {}, async stopAndExport() {}, async importAndReplay() {}, async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      },
    );
    await editor.open();
    globalThis.lazyEditorTest = {
      editor,
      resolveA(value) {
        if (resolveA) resolveA(value);
      },
      pendingA() {
        return resolveA !== undefined;
      },
    };
  });
  await rawOnlyPage.locator("#editor-raw-source").check();
  await rawOnlyPage.waitForFunction(() => document.querySelectorAll("#editor-stack-frame option").length >= 2);
  assert.deepEqual(
    await rawOnlyPage.locator("#editor-stack-frame option").evaluateAll((options) =>
      options.map(({ value }) => value).filter((value) => value.startsWith("raw:"))),
    ["raw:0", "raw:1", "raw:2"],
  );
  await rawOnlyPage.waitForFunction(() => document.querySelector("#editor-source")?.value === "A");
  await rawOnlyPage.locator("#editor-source").fill("A edited");
  await rawOnlyPage.locator("#editor-stack-frame").selectOption("raw:1");
  await rawOnlyPage.waitForFunction(() => document.querySelector("#editor-source")?.value === "B");
  await rawOnlyPage.locator("#editor-stack-frame").selectOption("raw:0");
  await rawOnlyPage.waitForFunction(() => globalThis.lazyEditorTest.pendingA());
  assert.equal(await rawOnlyPage.locator("#editor-source").isEditable(), false);
  assert.equal(await rawOnlyPage.locator("#editor-source-save").isDisabled(), true);
  await rawOnlyPage.locator("#editor-source").evaluate((source) => {
    source.value = "Stale buffer edit";
    source.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await rawOnlyPage.locator("#editor-source-save").dispatchEvent("click");
  await rawOnlyPage.evaluate(() => globalThis.lazyEditorTest.resolveA({ path: "ERB/A.ERB", layer: 0, text: "A late" }));
  await rawOnlyPage.waitForFunction(() => document.querySelector("#editor-source")?.value === "A edited");
  await rawOnlyPage.locator("#editor-stack-frame").selectOption("raw:1");
  await rawOnlyPage.waitForFunction(() => document.querySelector("#editor-source")?.value === "B");
  await rawOnlyPage.close();

  const heldReadPage = await browser.newPage();
  await heldReadPage.goto(new URL("../brera.html", import.meta.url).href);
  await heldReadPage.addScriptTag({ path: script });
  await heldReadPage.evaluate(async () => {
    const source = { path: "ERB/MAIN.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" };
    const runtime = { async inspect() { return { variables: new Map(), frames: [], sources: [source.path], sourceOrder: [0], approximations: [], skippedFunctions: [], execution: { functions: [], builtins: [], specialCapabilities: [] } }; } };
    const calls = [];
    const reader = {
      metadata: [{ path: source.path, layer: 0 }], length: 1,
      async read() { return source; },
      readAll(signal) { globalThis.heldReadSignal = signal; return new Promise(() => {}); },
      async close() {},
    };
    const editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(runtime, { profile: "emuEe", sources: [source] }, {
      rawMetadata: reader.metadata, rawReader: reader, rawIndexes: [0],
      targets: [{ writable: true, label: "Project", async write() { calls.push("write"); } }],
      build(raw) { return { profile: "emuEe", sources: raw }; },
    }, [], { cancel() {}, sourceReloadBusy(value) { calls.push(`busy:${value}`); } });
    await editor.open();
    globalThis.heldReadTest = { editor, calls };
  });
  await heldReadPage.locator('[data-tab="source"]').click();
  await heldReadPage.locator("#editor-raw-source").check();
  await heldReadPage.waitForFunction(() => document.querySelector("#editor-source")?.value.includes("SYSTEM_TITLE"));
  await heldReadPage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\n; edited\nRETURN\n");
  await heldReadPage.locator("#editor-source-save").click();
  await heldReadPage.waitForFunction(() => globalThis.heldReadTest.calls.includes("busy:true"));
  await heldReadPage.locator("#close-editor").click();
  await heldReadPage.waitForFunction(() => globalThis.heldReadTest.calls.includes("busy:false"));
  assert.equal(await heldReadPage.evaluate(() => globalThis.heldReadSignal.aborted), true);
  assert.deepEqual(await heldReadPage.evaluate(() => globalThis.heldReadTest.calls), ["busy:true", "busy:false"]);
  await heldReadPage.evaluate(async () => {
    await globalThis.heldReadTest.editor.open();
    const original = window.setTimeout;
    window.setTimeout = (callback, delay, ...args) => {
      if (delay === 30_000) {
        globalThis.expireHeldRead = callback;
        return 0;
      }
      return original(callback, delay, ...args);
    };
    globalThis.restoreHeldReadTimers = () => { window.setTimeout = original; };
  });
  await heldReadPage.locator("#editor-source-save").click();
  await heldReadPage.waitForFunction(() => globalThis.heldReadTest.calls.length === 3 && globalThis.expireHeldRead);
  await heldReadPage.evaluate(() => { globalThis.expireHeldRead(); globalThis.restoreHeldReadTimers(); });
  await heldReadPage.waitForFunction(() => globalThis.heldReadTest.calls.length === 4);
  assert.equal(await heldReadPage.locator("#editor-status").textContent(), "Source read timed out");
  assert.deepEqual(await heldReadPage.evaluate(() => globalThis.heldReadTest.calls), ["busy:true", "busy:false", "busy:true", "busy:false"]);
  await heldReadPage.close();

  const orderSavePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await orderSavePage.goto(new URL("../brera.html", import.meta.url).href);
  await orderSavePage.addScriptTag({ path: script });
  await orderSavePage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
    const bundle = {
      profile: "emuEe",
      sources: [
        { path: "Z/B.ERB", layer: 0, text: "@B\nPRINTL B\nRETURN\n" },
        { path: "Z/A.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nPRINTL A\nRETURN\n" },
      ],
      hotkeySource: { path: "HOTKEY.ERB", layer: 0, text: "@HOTKEY(KEY)\nRETURN -1\n" },
    };
    await runtime.load(bundle);
    await runtime.start();
    const raw = [bundle.sources[0], bundle.sources[1], bundle.hotkeySource];
    const writes = [];
    let readAllCount = 0;
    const reader = {
      length: raw.length,
      metadata: raw.map(({ path, layer }) => ({ path, layer })),
      async read(index) { return { ...raw[index] }; },
      async readAll() { readAllCount += 1; return raw.map((source) => ({ ...source })); },
      async close() {},
    };
    const editor = new BreraEditorTest.RuntimeEditor();
    const workspace = {
      rawMetadata: reader.metadata,
      rawReader: reader,
      rawIndexes: [2, 1, 0],
      targets: raw.map((source) => ({
        label: `Project · ${source.path}`,
        writable: true,
        async write(text) { writes.push({ path: source.path, text }); },
      })),
      build(nextRaw) {
        return {
          profile: "emuEe",
          sources: [nextRaw[0], nextRaw[1]],
          hotkeySource: nextRaw[2],
        };
      },
    };
    editor.attach(runtime, bundle, workspace, [], {
      async start() {}, async stopAndExport() {}, async importAndReplay() {},
      async exportRecent() {}, async exportDiagnostics() {},
      recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
    });
    await editor.open();
    globalThis.orderSaveTest = { editor, runtime, bundle, workspace, events, writes, readAllCount: () => readAllCount };
  });
  await orderSavePage.locator('[data-tab="source"]').click();
  await orderSavePage.locator("#editor-stack-frame").selectOption("frame:0");
  assert.equal(await orderSavePage.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nINPUT\nPRINTL A\nRETURN\n");
  await orderSavePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL queued\nRETURN\n");
  await orderSavePage.evaluate(() => {
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    globalThis.releaseQueuedSave = release;
    void BreraEditorTest.coordinateSessionOperation(globalThis.orderSaveTest.runtime, () => gate);
  });
  await orderSavePage.locator("#editor-source-save").click();
  await orderSavePage.locator("#editor-raw-source").check();
  await orderSavePage.evaluate(() => globalThis.releaseQueuedSave());
  await orderSavePage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("Source changed before the save started"));
  assert.deepEqual(await orderSavePage.evaluate(() => globalThis.orderSaveTest.writes), []);
  await orderSavePage.locator("#editor-raw-source").uncheck();
  await orderSavePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL A memory patched\nRETURN\n");
  await orderSavePage.locator("#editor-source-save").click();
  await orderSavePage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("Temporary edit applied"));
  assert.equal(await orderSavePage.evaluate(() => globalThis.orderSaveTest.readAllCount()), 0);
  const memoryResult = await orderSavePage.evaluate(() => {
    const bundle = globalThis.orderSaveTest.editor.activeBundle();
    return bundle.sources.map(({ path, text }) => ({ path, text }));
  });
  assert.deepEqual(memoryResult, [
    { path: "Z/B.ERB", text: "@B\nPRINTL B\nRETURN\n" },
    { path: "Z/A.ERB", text: "@SYSTEM_TITLE\nINPUT\nPRINTL A memory patched\nRETURN\n" },
  ]);
  await orderSavePage.locator("#editor-raw-source").check();
  assert.equal(await orderSavePage.locator("#editor-source").inputValue(), "@SYSTEM_TITLE\nINPUT\nPRINTL A\nRETURN\n");
  await orderSavePage.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL A raw patched\nRETURN\n");
  await orderSavePage.locator("#editor-source-save").click();
  await orderSavePage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("Saved to Project"));
  const rawResult = await orderSavePage.evaluate(() => ({
    bundle: globalThis.orderSaveTest.editor.activeBundle().sources.map(({ path, text }) => ({ path, text })),
    writes: globalThis.orderSaveTest.writes,
  }));
  assert.deepEqual(rawResult.bundle, [
    { path: "Z/B.ERB", text: "@B\nPRINTL B\nRETURN\n" },
    { path: "Z/A.ERB", text: "@SYSTEM_TITLE\nINPUT\nPRINTL A raw patched\nRETURN\n" },
  ]);
  assert.deepEqual(rawResult.writes, [{
    path: "Z/A.ERB",
    text: "@SYSTEM_TITLE\nINPUT\nPRINTL A raw patched\nRETURN\n",
  }]);
  assert.equal(await orderSavePage.evaluate(() => globalThis.orderSaveTest.readAllCount()), 1);
  await orderSavePage.evaluate(async () => {
    await globalThis.orderSaveTest.runtime.dispose();
    const values = [
      { path: "Z/SAME.ERB", layer: 0, text: "first duplicate" },
      { path: "Z/SAME.ERB", layer: 0, text: "second duplicate" },
    ];
    const runtime = {
      async inspect() {
        return {
          variables: new Map(),
          frames: [{ function: "SYSTEM_TITLE", span: { source: 0, line: 1, column: 1, length: 1 } }],
          sources: ["Z/SAME.ERB", "Z/SAME.ERB"],
          sourceOrder: [1, 0],
          approximations: [],
          compileStats: null,
          skippedFunctions: [],
          execution: { functions: [], builtins: [], specialCapabilities: [] },
        };
      },
    };
    const editor = globalThis.orderSaveTest.editor;
    editor.attach(
      runtime,
      { profile: "emuEe", sources: values.map((source) => ({ ...source })) },
      {
        raw: values,
        targets: values.map(() => ({ label: "Project · test", writable: true, async write() {} })),
        build(raw) { return { profile: "emuEe", sources: raw.map((source) => ({ ...source })) }; },
      },
      [],
      {
        async start() {}, async stopAndExport() {}, async importAndReplay() {},
        async exportRecent() {}, async exportDiagnostics() {},
        recentStatus() { return { steps: 0, bytes: 0 }; }, cancel() {},
      },
    );
    await editor.open();
  });
  await orderSavePage.locator("#editor-raw-source").uncheck();
  await orderSavePage.locator('[data-tab="source"]').click();
  await orderSavePage.locator("#editor-stack-frame").selectOption("frame:0");
  assert.equal(await orderSavePage.locator("#editor-source").inputValue(), "second duplicate");
  await orderSavePage.close();

  const freshnessPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await freshnessPage.goto(new URL("../brera.html", import.meta.url).href);
  await freshnessPage.addScriptTag({ path: script });
  await freshnessPage.evaluate(async () => {
    const events = [];
    let editor;
    const runtime = BreraEditorTest.createRuntimeController({ onEvent(event) { events.push(event); editor?.handleEvent(event); } });
    const source = { path: "ERB/FRESH.ERB", layer: 0, text: "#DIM MYSCALAR\n#DIM CONST LOCKVALUE, 2 = 1,2\n@SYSTEM_TITLE\nMYSCALAR = 1\nINPUT\nMYSCALAR = 2\nINPUT\nRETURN\n" };
    const bundle = { profile: "emuEe", sources: [source] };
    await runtime.load(bundle);
    await runtime.start();
    while (!events.some(({ type }) => type === "needInput")) await new Promise(resolve => setTimeout(resolve, 0));
    editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(runtime, bundle, { raw: [source], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
    await editor.open();
    globalThis.freshnessTest = { editor, runtime };
  });
  const freshnessFilter = freshnessPage.locator("#editor-var-filter");
  await freshnessPage.locator('[data-tab="source"]').click();
  await freshnessPage.evaluate(() => globalThis.freshnessTest.editor.refresh());
  await freshnessPage.evaluate(() => {
    const runtime = globalThis.freshnessTest.runtime;
    const inspect = runtime.inspect.bind(runtime);
    let release;
    globalThis.freshnessGate = new Promise(resolve => { release = resolve; });
    runtime.inspect = async (...args) => {
      const result = await inspect(...args);
      await globalThis.freshnessGate;
      return result;
    };
    globalThis.releaseFreshness = () => { runtime.inspect = inspect; release(); };
  });
  await freshnessPage.locator('[data-tab="vars"]').click();
  assert.equal(await freshnessPage.locator(".editor-var-row").count(), 0);
  await freshnessPage.evaluate(() => globalThis.releaseFreshness());
  await freshnessPage.waitForFunction(() => document.querySelector(".editor-var-row"));
  await freshnessFilter.fill("MYSCALAR LOCKVALUE CHARANUM");
  const freshnessRow = name => freshnessPage.locator(".editor-var-row").filter({ has: freshnessPage.locator(".editor-var-name", { hasText: new RegExp(`^${name}$`) }) }).locator("input");
  await freshnessRow("MYSCALAR").fill("30");
  assert.equal(await freshnessRow("LOCKVALUE").evaluate(field => field.readOnly), true);
  assert.equal(await freshnessRow("CHARANUM").evaluate(field => field.readOnly), true);
  await freshnessRow("MYSCALAR").dispatchEvent("compositionstart");
  await freshnessPage.evaluate(() => globalThis.freshnessTest.runtime.submitInput("0"));
  await freshnessPage.waitForFunction(() => [...document.querySelectorAll(".editor-var-row")].some(row => row.querySelector(".editor-var-name")?.textContent === "MYSCALAR" && row.querySelector("input")?.classList.contains("editor-conflict")));
  assert.equal(await freshnessRow("MYSCALAR").inputValue(), "30");
  assert.match(await freshnessRow("MYSCALAR").getAttribute("title"), /changed from 1 to 2/);
  await freshnessRow("MYSCALAR").dispatchEvent("compositionend");
  await freshnessPage.locator("#editor-vars-apply").click();
  await freshnessPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
  assert.equal(Number(await freshnessPage.evaluate(async () => (await globalThis.freshnessTest.runtime.inspect()).variables.get("MYSCALAR").value)), 30);
  await freshnessPage.evaluate(() => globalThis.freshnessTest.runtime.dispose());
  await freshnessPage.close();

  for (const lineBreak of ["\n", "\r\n", "\r"]) {
    const variablePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
    await variablePage.goto(new URL("../brera.html", import.meta.url).href);
    await variablePage.addScriptTag({ path: script });
    await variablePage.evaluate(async (lineBreak) => {
      const events = [];
      const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
      const chars = [...lineBreak].map((char) => `UNICODE(${char.charCodeAt(0)})`).join(" + ");
      const source = { path: "ERB/VARIABLE.ERB", layer: 0, text: `#DIMS S\n#DIM X\n@SYSTEM_TITLE\nS '= "A" + ${chars} + "B"\nINPUT\nRETURN\n` };
      const bundle = { profile: "emuEe", sources: [source] };
      await runtime.load(bundle);
      await runtime.start();
      while (!events.some((event) => event.type === "needInput")) await new Promise((resolve) => setTimeout(resolve, 0));
      const editor = new BreraEditorTest.RuntimeEditor();
      editor.attach(runtime, bundle, { raw: [source], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
      await editor.open();
      globalThis.variableTest = { editor, runtime };
    }, lineBreak);
    const row = variablePage.locator(".editor-var-row").filter({ has: variablePage.locator(".editor-var-name", { hasText: /^S(?: \(JSON\))?$/ }) });
    const field = row.locator("textarea");
    const original = `A${lineBreak}B`;
    const edited = `${original}!`;
    const display = (value) => lineBreak.includes("\r") ? JSON.stringify(value) : value;
    assert.equal(await field.inputValue(), display(original));
    const integer = variablePage.locator(".editor-var-row").filter({ has: variablePage.locator(".editor-var-name", { hasText: /^X$/ }) }).locator("input");
    await integer.fill("1");
    await variablePage.locator("#editor-vars-apply").click();
    await variablePage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
    assert.equal(await variablePage.evaluate(async () => (await globalThis.variableTest.runtime.inspect()).variables.get("S").value), original);
    await field.fill(display(edited));
    await variablePage.evaluate(async (lineBreak) => {
      await BreraEditorTest.mutateRuntimeVariables(globalThis.variableTest.runtime, [["S", { type: "string", value: lineBreak.includes("\r") ? "external" : "external\r\nvalue" }]]);
      await globalThis.variableTest.editor.refresh();
    }, lineBreak);
    assert.equal(await field.inputValue(), display(edited));
    await variablePage.locator("#editor-vars-apply").click();
    await variablePage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
    assert.equal(await variablePage.evaluate(async () => (await globalThis.variableTest.runtime.inspect()).variables.get("S").value), edited);
    await variablePage.evaluate(() => globalThis.variableTest.runtime.dispose());
    await variablePage.close();
  }

  for (const refresh of [false, true]) {
    const targetPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
    await targetPage.goto(new URL("../brera.html", import.meta.url).href);
    await targetPage.addScriptTag({ path: script });
    await targetPage.evaluate(async () => {
      const events = [];
      const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
      const source = { path: "ERB/TARGET.ERB", layer: 0, text: "#DIM CHARADATA VALUE, 2\n#DIM SCORE\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nVALUE:0:0 = 42\nVALUE:1:0 = 42\nINPUT\nRETURN\n" };
      const bundle = { profile: "emuEe", sources: [source] };
      await runtime.load(bundle);
      await runtime.start();
      while (!events.some(({ type }) => type === "needInput")) await new Promise((resolve) => setTimeout(resolve, 0));
      const editor = new BreraEditorTest.RuntimeEditor();
      editor.attach(runtime, bundle, { raw: [source], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
      await editor.open();
      globalThis.targetDraftTest = { editor, runtime };
    });
    const row = targetPage.locator(".editor-var-row").filter({ has: targetPage.locator(".editor-var-name", { hasText: /^VALUE$/ }) });
    await row.locator("input").fill("99");
    await targetPage.evaluate(() => BreraEditorTest.mutateRuntimeVariables(globalThis.targetDraftTest.runtime, [["TARGET", { type: "int", value: 0 }]]));
    if (refresh) {
      await targetPage.evaluate(() => globalThis.targetDraftTest.editor.refresh());
      assert.equal(await row.locator("input").evaluate((input) => input.classList.contains("editor-conflict")), true);
      assert.match(await row.locator("input").getAttribute("title"), /VALUE:1,0/);
    }
    await targetPage.locator("#editor-vars-apply").click();
    await targetPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
    const values = await targetPage.evaluate(async () => {
      const { variables } = await globalThis.targetDraftTest.runtime.inspect();
      return [variables.get("VALUE:0,0")?.value, variables.get("VALUE:1,0")?.value];
    });
    assert.deepEqual(values.map(Number), [42, 99]);
    assert.equal(await targetPage.locator("#editor-vars-apply").isDisabled(), true);
    await targetPage.evaluate(async () => {
      await BreraEditorTest.mutateRuntimeVariables(globalThis.targetDraftTest.runtime, [["VALUE:1,0", { type: "int", value: 123 }]]);
      await globalThis.targetDraftTest.editor.refresh();
    });
    await targetPage.locator("#editor-var-filter").fill("SCORE");
    await targetPage.locator(".editor-var-row").filter({ has: targetPage.locator(".editor-var-name", { hasText: /^SCORE$/ }) }).locator("input").fill("7");
    await targetPage.locator("#editor-vars-apply").click();
    await targetPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("1 variable change applied"));
    assert.equal(Number(await targetPage.evaluate(async () => (await globalThis.targetDraftTest.runtime.inspect()).variables.get("VALUE:1,0").value)), 123);
    await targetPage.evaluate(() => globalThis.targetDraftTest.runtime.dispose());
    await targetPage.close();
  }

  const exactDraftPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await exactDraftPage.goto(new URL("../brera.html", import.meta.url).href);
  await exactDraftPage.addScriptTag({ path: script });
  await exactDraftPage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
    const source = { path: "ERB/EXACT.ERB", layer: 0, text: "#DIM CHARADATA VALUE, 2\n#DIM CELL, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nVALUE:0:0 = 42\nVALUE:1:0 = 42\nCELL:1 = 42\nINPUT\nCELL:1 = 0\nVALUE:1:0 = 123\nTARGET = 0\nCALL WORK\nINPUT\nRETURN\n@WORK\n#DIM CELL, 2\nCELL:1 = 123\nINPUT\nRETURN\n" };
    const bundle = { profile: "emuEe", sources: [source] };
    await runtime.load(bundle);
    await runtime.start();
    while (!events.some(({ type }) => type === "needInput")) await new Promise((resolve) => setTimeout(resolve, 0));
    const editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(runtime, bundle, { raw: [source], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
    await editor.open();
    globalThis.exactDraftTest = { editor, runtime, events };
  });
  const exactRow = (name) => exactDraftPage.locator(".editor-var-row").filter({ has: exactDraftPage.locator(".editor-var-name", { hasText: new RegExp(`^${name}$`) }) }).locator("input");
  await exactDraftPage.locator("#editor-var-filter").fill("CELL VALUE");
  await exactRow("CELL:1").fill("99");
  await exactRow("VALUE").fill("99");
  await exactDraftPage.evaluate(async () => {
    await globalThis.exactDraftTest.runtime.submitInput("1");
    while (globalThis.exactDraftTest.events.filter(({ type }) => type === "needInput").length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
    await globalThis.exactDraftTest.editor.refresh();
  });
  assert.equal(await exactRow("CELL:1").inputValue(), "99");
  assert.equal(await exactDraftPage.locator('[data-unavailable-variable="CELL:1"]').count(), 0);
  await exactRow("VALUE").fill("42");
  await exactRow("CELL:1").fill("123");
  assert.equal(await exactDraftPage.locator("#editor-vars-apply").isEnabled(), true);
  await exactDraftPage.locator("#editor-vars-apply").click();
  await exactDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("2 variable changes applied"));
  const exactValues = await exactDraftPage.evaluate(async () => {
    const { variables } = await globalThis.exactDraftTest.runtime.inspect();
    return [variables.get("CELL:1")?.value, variables.get("VALUE:1,0")?.value];
  });
  assert.deepEqual(exactValues.map(Number), [123, 42]);
  assert.equal(await exactDraftPage.locator("#editor-vars-apply").isDisabled(), true);
  await exactRow("VALUE").fill("90");
  await exactRow("VALUE:0,0").fill("090");
  await exactDraftPage.locator("#editor-vars-apply").click();
  await exactDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("1 variable change applied"));
  assert.equal(await exactRow("VALUE").inputValue(), "90");
  assert.equal(await exactRow("VALUE:0,0").inputValue(), "90");
  await exactRow("VALUE").fill("91");
  await exactRow("VALUE:0,0").fill("92");
  await exactRow("CELL:1").fill("200");
  await exactDraftPage.locator("#editor-vars-apply").click();
  await exactDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("Drafts for VALUE and VALUE:0,0 target VALUE:0,0 with different values"));
  assert.deepEqual(await exactDraftPage.evaluate(async () => {
    const { variables } = await globalThis.exactDraftTest.runtime.inspect();
    return [Number(variables.get("VALUE:0,0")?.value), Number(variables.get("CELL:1")?.value)];
  }), [90, 123]);
  assert.equal(await exactRow("VALUE").inputValue(), "91");
  assert.equal(await exactRow("VALUE:0,0").inputValue(), "92");
  await exactRow("VALUE:0,0").fill("91");
  await exactDraftPage.locator("#editor-vars-apply").click();
  await exactDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("2 variable changes applied"));
  assert.equal(await exactRow("VALUE").inputValue(), "91");
  assert.equal(await exactRow("CELL:1").inputValue(), "200");
  await exactDraftPage.evaluate(() => globalThis.exactDraftTest.runtime.dispose());
  await exactDraftPage.close();

  const missingDraftPage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await missingDraftPage.goto(new URL("../brera.html", import.meta.url).href);
  await missingDraftPage.addScriptTag({ path: script });
  await missingDraftPage.evaluate(async () => {
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({ onEvent: (event) => events.push(event) });
    const source = { path: "ERB/DRAFT.ERB", layer: 0, text: "#DIM CHARADATA VALUE, 2\n#DIM SCORE\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nVALUE:0:0 = 42\nVALUE:1:0 = 42\nINPUT\nDELCHARA 1\nTARGET = 0\nINPUT\nDELALLCHARA\nINPUT\nRETURN\n" };
    const bundle = { profile: "emuEe", sources: [source] };
    await runtime.load(bundle);
    await runtime.start();
    while (!events.some(({ type }) => type === "needInput")) await new Promise((resolve) => setTimeout(resolve, 0));
    const editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(runtime, bundle, { raw: [source], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
    await editor.open();
    globalThis.missingDraftTest = { editor, runtime, events };
  });
  const missingRow = (name) => missingDraftPage.locator(".editor-var-row").filter({ has: missingDraftPage.locator(".editor-var-name", { hasText: new RegExp(`^${name}$`) }) }).locator("input");
  await missingDraftPage.locator("#editor-var-filter").fill("VALUE");
  await missingRow("VALUE").fill("99");
  await missingDraftPage.locator("#editor-var-filter").fill("SCORE");
  await missingRow("SCORE").fill("7");
  await missingDraftPage.evaluate(async () => {
    await globalThis.missingDraftTest.runtime.submitInput("1");
    while (globalThis.missingDraftTest.events.filter(({ type }) => type === "needInput").length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
    await globalThis.missingDraftTest.editor.refresh();
  });
  const unavailable = missingDraftPage.locator('[data-unavailable-variable="VALUE"]');
  await unavailable.waitFor();
  assert.match(await unavailable.textContent(), /VALUE:1,0/);
  assert.equal(await missingRow("SCORE").inputValue(), "7");
  await missingDraftPage.locator("#editor-var-filter").fill("VALUE");
  await missingRow("VALUE").fill("42");
  assert.equal(await unavailable.isVisible(), true);
  await missingDraftPage.locator("#editor-var-filter").fill("SCORE");
  await missingDraftPage.locator("#editor-vars-apply").click();
  await missingDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("unavailable"));
  await unavailable.getByRole("button", { name: "Discard draft for VALUE" }).click();
  await missingDraftPage.locator("#editor-vars-apply").click();
  await missingDraftPage.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("1 variable change applied"));
  assert.equal(Number(await missingDraftPage.evaluate(async () => (await globalThis.missingDraftTest.runtime.inspect()).variables.get("SCORE").value)), 7);
  await missingDraftPage.locator("#editor-var-filter").fill("VALUE");
  await missingRow("VALUE").fill("88");
  await missingDraftPage.evaluate(async () => {
    await globalThis.missingDraftTest.runtime.submitInput("1");
    while (globalThis.missingDraftTest.events.filter(({ type }) => type === "needInput").length < 3) await new Promise((resolve) => setTimeout(resolve, 0));
    await globalThis.missingDraftTest.editor.refresh();
  });
  await unavailable.waitFor();
  assert.equal(await missingRow("VALUE").count(), 0);
  await unavailable.getByRole("button", { name: "Discard draft for VALUE" }).click();
  assert.equal(await missingDraftPage.locator("#editor-vars-apply").isDisabled(), true);
  await missingDraftPage.evaluate(() => globalThis.missingDraftTest.runtime.dispose());
  await missingDraftPage.close();

  const largePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await largePage.goto(new URL("../brera.html", import.meta.url).href);
  await largePage.addScriptTag({ path: script });
  await largePage.evaluate(() => {
    const panel = document.querySelector("#editor-panel");
    panel.replaceWith(panel.cloneNode(true));
  });
  await largePage.evaluate(async () => {
    const sources = [
      { path: "ERB/LARGE.ERB", layer: 0, text: "; large source line\n".repeat(20000) },
      { path: "ERB/SMALL.ERB", layer: 0, text: "; small source\n" },
    ];
    const runtime = {
      async inspect() {
        return {
          variables: new Map(), frames: [], sources: sources.map(({ path }) => path),
          approximations: [], compileStats: null, skippedFunctions: [],
          execution: { functions: [], builtins: [], specialCapabilities: [] },
        };
      },
    };
    const editor = new BreraEditorTest.RuntimeEditor();
    const reader = {
      length: sources.length,
      metadata: sources.map(({ path, layer }) => ({ path, layer })),
      async read(index) {
        if (index === 1 && globalThis.holdLargeSourceRead) {
          await new Promise((resolve) => { globalThis.releaseLargeSourceRead = resolve; });
        }
        return { ...sources[index] };
      },
      async readAll() { return sources.map((source) => ({ ...source })); },
      async close() {},
    };
    editor.attach(runtime, { profile: "emuEe", sources }, {
      rawMetadata: reader.metadata, rawReader: reader, rawIndexes: [0, 1],
      targets: sources.map(() => ({ label: "test", writable: true, async write() {} })),
      build(raw) { return { profile: "emuEe", sources: raw }; },
    }, [], { cancel() {} });
    await editor.open();
    globalThis.largeSourceEditor = editor;
  });
  await largePage.locator('[data-tab="source"]').click();
  const largeSource = largePage.locator(".cm-content");
  await largeSource.waitFor();
  assert.equal(await largePage.locator("#editor-source").isHidden(), true);
  assert.ok(await largePage.locator(".cm-line").count() < 1000);
  assert.ok(await largePage.locator(".cm-editor").evaluate((element) =>
    Math.abs(element.getBoundingClientRect().width - element.parentElement.clientWidth) < 2));
  await largeSource.click({ position: { x: 20, y: 10 } });
  await largePage.keyboard.press("Home");
  await largePage.keyboard.type("X");
  await largePage.waitForFunction(() => document.querySelector(".cm-editor")?.classList.contains("editor-dirty"));
  assert.match(await largeSource.textContent(), /^X; large source line/);
  await largePage.keyboard.press("Control+z");
  await largePage.waitForFunction(() => !document.querySelector(".cm-editor")?.classList.contains("editor-dirty"));
  assert.match(await largeSource.textContent(), /^; large source line/);
  await largePage.keyboard.type("Y");
  await largePage.waitForFunction(() => document.querySelector(".cm-editor")?.classList.contains("editor-dirty"));
  await largePage.keyboard.press("Control+f");
  await largePage.locator(".cm-search input[name=search]").fill("large source");
  await largeSource.focus();
  await largePage.keyboard.press("Escape");
  assert.equal(await largePage.locator("#editor-panel").isVisible(), true);
  assert.equal(await largePage.locator(".cm-search").count(), 0);
  await largeSource.focus();
  await largePage.keyboard.press("Control+a");
  await largePage.keyboard.insertText("replacement");
  await largePage.waitForFunction(() => document.querySelector(".cm-content")?.textContent === "replacement");
  await largePage.locator("#editor-source-refresh").click();
  await largePage.waitForFunction(() => document.querySelector(".cm-content")?.textContent === "replacement");
  await largeSource.focus();
  await largePage.keyboard.press("Control+z");
  await largePage.waitForFunction(() => document.querySelector(".cm-content")?.textContent?.startsWith("Y; large source line"));
  await largePage.locator("#editor-stack-frame").selectOption("source:1");
  await largePage.waitForFunction(() => document.querySelector("#editor-source")?.value === "; small source\n");
  await largePage.locator("#editor-stack-frame").selectOption("source:0");
  await largeSource.waitFor();
  assert.match(await largeSource.textContent(), /^Y; large source line/);
  await largePage.locator("#editor-raw-source").check();
  await largePage.waitForFunction(() => document.querySelector(".cm-content")?.textContent?.startsWith("; large source line"));
  await largePage.evaluate(() => { globalThis.holdLargeSourceRead = true; });
  await largePage.locator("#editor-stack-frame").selectOption("source:1");
  await largePage.waitForFunction(() => typeof globalThis.releaseLargeSourceRead === "function");
  assert.equal(await largeSource.getAttribute("contenteditable"), "false");
  assert.equal(await largePage.locator("#editor-source-save").isDisabled(), true);
  await largePage.evaluate(() => globalThis.releaseLargeSourceRead());
  await largePage.waitForFunction(() => document.querySelector("#editor-source")?.value === "; small source\n");
  assert.equal(await largePage.locator("#editor-source").isEditable(), true);
  await largePage.evaluate(() => globalThis.largeSourceEditor.detach());
  await largePage.close();

  const pausedLargePage = await browser.newPage({ viewport: { width: 900, height: 600 } });
  await pausedLargePage.goto(new URL("../brera.html", import.meta.url).href);
  await pausedLargePage.addScriptTag({ path: script });
  await pausedLargePage.evaluate(() => {
    const panel = document.querySelector("#editor-panel");
    panel.replaceWith(panel.cloneNode(true));
  });
  await pausedLargePage.evaluate(async () => {
    let editor;
    const events = [];
    const runtime = BreraEditorTest.createRuntimeController({
      onEvent(event) { events.push(event); editor?.handleEvent(event); },
    });
    const source = { path: "ERB/LARGE.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nPRINTL first\nINPUT\nRETURN\n" + "; padding line\n".repeat(20000) };
    const bundle = { profile: "emuEe", sources: [source] };
    await runtime.load(bundle);
    await runtime.start();
    while (!events.some(({ type }) => type === "needInput")) await new Promise((resolve) => setTimeout(resolve, 0));
    editor = new BreraEditorTest.RuntimeEditor();
    editor.attach(runtime, bundle, { raw: [source], rawIndexes: [0], targets: [], build(raw) { return { profile: "emuEe", sources: raw }; } }, []);
    await editor.open();
    globalThis.pausedLargeSource = { editor, runtime, events };
  });
  await pausedLargePage.locator('[data-tab="source"]').click();
  await pausedLargePage.locator(".cm-line").nth(2).click();
  await pausedLargePage.keyboard.press("F9");
  await pausedLargePage.waitForFunction(() => document.querySelector("#editor-breakpoints")?.textContent?.includes("0:3"));
  await pausedLargePage.evaluate(() => globalThis.pausedLargeSource.runtime.submitInput("1"));
  await pausedLargePage.waitForFunction(() => globalThis.pausedLargeSource.events.some(({ type }) => type === "debugPause"));
  await pausedLargePage.waitForFunction(() => document.querySelector(".cm-content")?.getAttribute("contenteditable") === "false");
  await pausedLargePage.locator(".cm-line").nth(3).click();
  await pausedLargePage.keyboard.press("F9");
  await pausedLargePage.waitForFunction(() => document.querySelector("#editor-breakpoints")?.textContent?.includes("0:4"));
  await pausedLargePage.keyboard.press("Control+f");
  await pausedLargePage.locator(".cm-search input[name=search]").waitFor();
  await pausedLargePage.keyboard.press("Escape");
  assert.equal(await pausedLargePage.locator("#editor-panel").isVisible(), true);
  assert.equal(await pausedLargePage.locator(".cm-search").count(), 0);
  const pausedText = await pausedLargePage.locator(".cm-content").textContent();
  await pausedLargePage.locator(".cm-content").focus();
  await pausedLargePage.keyboard.type("unexpected");
  assert.equal(await pausedLargePage.locator(".cm-content").textContent(), pausedText);
  await pausedLargePage.evaluate(() => globalThis.pausedLargeSource.runtime.dispose());
  await pausedLargePage.close();
} finally {
  await browser.close();
}

console.log("editor browser ok");
