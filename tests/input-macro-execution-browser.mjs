import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/input-macro-execution-browser.js";
await build({
  entryPoints: ["web/runtime/input-macro.ts"],
  bundle: true,
  format: "iife",
  globalName: "BreraInputMacroTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><button id='focus'>focus</button>");
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const submit = [];
    let cleared = 0;
    const pause = () => new Promise(resolve => setTimeout(resolve, 0));
    const waits = [
      { kind: "enterKey", timeoutMs: null, acceptInput: true },
      { kind: "anyKey", timeoutMs: null, acceptInput: true },
      { kind: "integer", timeoutMs: null, acceptInput: true },
    ];
    let waitIndex = 0;
    const completed = await BreraInputMacroTest.runInputMacroSteps(
      [
        { value: "1", messageSkip: true },
        { value: "2", messageSkip: false },
      ],
      () => waits[waitIndex] ?? null,
      async (value, messageSkip) => {
        submit.push([value, messageSkip]);
        waitIndex += 1;
        await pause();
      },
      new AbortController().signal,
      async () => { cleared += 1; },
    );

    const controller = new AbortController();
    const cancelledInputs = [];
    let cancelledClears = 0;
    let cancellationWait = { kind: "enterKey", timeoutMs: null, acceptInput: true };
    const escape = () => controller.abort(new DOMException("Escape", "AbortError"));
    document.addEventListener("keydown", event => {
      if (event.key === "Escape") escape();
    }, { once: true });
    const cancelled = BreraInputMacroTest.runInputMacroSteps(
      [{ value: "", messageSkip: true }],
      () => cancellationWait,
      async (value) => {
        cancelledInputs.push(value);
        await pause();
        if (cancelledInputs.length === 2) {
          document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
        }
      },
      controller.signal,
      async () => { cancelledClears += 1; },
    ).then(() => "finished", error => error.name);
    const cancelName = await cancelled;

    let forcedWait = { kind: "enterKey", timeoutMs: null, acceptInput: true };
    const forcedInputs = [];
    let forcedClears = 0;
    let forcedIndex = 0;
    const forcedResult = await BreraInputMacroTest.runInputMacroSteps(
      [
        { value: "a", messageSkip: true },
        { value: "b", messageSkip: false },
      ],
      () => forcedWait,
      async value => {
        forcedInputs.push(value);
        forcedIndex += 1;
        forcedWait = forcedIndex === 1
          ? { kind: "enterKey", timeoutMs: null, acceptInput: true, stopMesskip: true }
          : { kind: "integer", timeoutMs: null, acceptInput: true };
      },
      new AbortController().signal,
      async () => { forcedClears += 1; },
    );

    const timedInputs = [];
    const timedResult = await BreraInputMacroTest.runInputMacroSteps(
      [{ value: "t", messageSkip: true }],
      () => ({ kind: "enterKey", timeoutMs: 50, acceptInput: false }),
      async value => { timedInputs.push(value); },
      new AbortController().signal,
    );

    return {
      completed,
      submit,
      cleared,
      cancelName,
      cancelledInputs,
      cancelledClears,
      forcedResult,
      forcedInputs,
      forcedClears,
      timedResult,
      timedInputs,
    };
  });
  assert.equal(result.completed, "complete");
  assert.deepEqual(result.submit, [["1", true], ["", true], ["2", false]]);
  assert.equal(result.cleared, 1, "NeedValue stops the VM-visible macro skip mode");
  assert.equal(result.cancelName, "AbortError");
  assert.deepEqual(result.cancelledInputs, ["", ""]);
  assert.equal(result.cancelledClears, 1, "Escape clears macro skip without consuming another wait");
  assert.equal(result.forcedResult, "complete");
  assert.deepEqual(result.forcedInputs, ["a", "b"]);
  assert.equal(result.forcedClears, 1, "StopMesskip ends only the current skip phase");
  assert.equal(result.timedResult, "timed");
  assert.deepEqual(result.timedInputs, []);
  console.log("input macro execution browser ok");
} finally {
  await browser.close();
}
