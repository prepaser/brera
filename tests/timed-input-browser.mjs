import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { gunzipSync } from "node:zlib";
import { pathToFileURL } from "node:url";
import { decode } from "@msgpack/msgpack";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({ stdin: {
  contents: 'export {createRuntimeController, runtimeInputCountdown, runtimeState, snapshotRuntime, restoreRuntime} from "./web/runtime/controller.ts"; export {decodePacket, encodePacket} from "./web/runtime/protocol.ts";',
  resolveDir: process.cwd(),
}, bundle: true, write: false, format: "iife", globalName: "TimerTest", define: { __BRERA_CORE_HASH__: '"timed-input-test"' } });
const testHtml = process.env.BRERA_TEST_HTML
  ? pathToFileURL(resolve(process.env.BRERA_TEST_HTML)).href
  : new URL("../brera.html", import.meta.url).href;
const browser = await launchChromium();
let page;
try {
  page = await browser.newPage();
  page.on("pageerror", error => console.error(error));
  await page.goto(testHtml);
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const state = await page.evaluate(async () => {
    const rt = TimerTest.createRuntimeController();
    const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
    try {
      await rt.load({ profile: "emuEe", sources: [{ path: "ERB/TIMER.ERB", layer: 0,
        text: '@SYSTEM_TITLE\nTINPUT 10000, 7, 1, "expired"\nINPUT\nRETURN\n' }] });
      await rt.start();
      await delay(180);
      const before = TimerTest.runtimeInputCountdown(rt);
      let rejected = false;
      try { await rt.submitInput(""); } catch { rejected = true; }
      const after = TimerTest.runtimeInputCountdown(rt);
      const snapshot = await TimerTest.snapshotRuntime(rt);
      await delay(150);
      await TimerTest.restoreRuntime(rt, snapshot);
      const restored = TimerTest.runtimeInputCountdown(rt);
      await rt.submitInput("4");
      await delay(30);
      const stopped = TimerTest.runtimeInputCountdown(rt);
      const zero = TimerTest.createRuntimeController();
      const noTimer = TimerTest.createRuntimeController();
      try {
        await noTimer.load({ profile: "emuEe", sources: [{ path: "ERB/NO-TIMER.ERB", layer: 0,
          text: '@SYSTEM_TITLE\nTWAIT 0, 1\nPRINTL done\nRETURN\n' }] });
        await noTimer.start();
        await delay(50);
        const noTimerState = TimerTest.runtimeState(noTimer);
        await zero.load({ profile: "emuEe", sources: [{ path: "ERB/ZERO.ERB", layer: 0,
          text: '@SYSTEM_TITLE\nTINPUT 10000, 7\nPRINTL done\nRETURN\n' }] });
        await zero.start();
        const snapshot = TimerTest.decodePacket(await TimerTest.snapshotRuntime(zero));
        snapshot.inputTimeoutRemaining = 0;
        await TimerTest.restoreRuntime(zero, TimerTest.encodePacket(snapshot));
        await delay(50);
        return { before, after, restored, stopped, rejected, noTimerState, zeroState: TimerTest.runtimeState(zero) };
      } finally {
        zero.dispose();
        noTimer.dispose();
      }
    } finally { rt.dispose(); }
  });
  assert.equal(state.rejected, true, "empty timed integer input used the timeout default");
  assert.ok(state.after <= state.before + 20, JSON.stringify(state));
  assert.ok(state.restored <= state.after + 20 && state.restored > state.after - 500, JSON.stringify(state));
  assert.equal(state.stopped, null);
  assert.equal(state.noTimerState, "waitingInput", JSON.stringify(state));
  assert.equal(state.zeroState, "halted", JSON.stringify(state));

  await page.route("https://timer.invalid/**", async route => {
    const headers = { "access-control-allow-origin": "*", "access-control-allow-methods": "GET, PROPFIND" };
    const method = route.request().method();
    if (method === "OPTIONS") return route.fulfill({ status: 204, headers });
    if (method === "PROPFIND") return route.fulfill({ status: 405, headers });
    const path = new URL(route.request().url()).pathname;
    const bodies = {
      "/game/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/expiry/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/expiry/TEST.ERB": '@SYSTEM_TITLE\nTINPUT 200, 7, 0, ""\nPRINTL timeout-resumed\nFOR I, 0, 100000000\nNEXT\nINPUT\nRETURN\n',
      "/race/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/race/TEST.ERB": '@SYSTEM_TITLE\nPRINTBUTTON "[1] timed", 1\nTINPUT 2000, 7, 1, "expired"\nINPUT\nRETURN\n',
      "/game/TEST.ERB": '@SYSTEM_TITLE\nSETCOLOR 255,0,0\nPRINTL timed integer\nLOCAL = MOVETEXTBOX(10,5,200)\nTINPUT 120000, 7, 1, "expired"\nPRINTSL DRAWLINESTR\nPRINTFORML manual={RESULT}\nTINPUT 700, 8, 1, "expired"\nPRINTFORML expired={RESULT}\nTINPUTS 120000, "fallback", 0, ""\nPRINTFORML string=[%RESULTS%]\nINPUT\nPRINTFORML done={RESULT}\nTINPUT 120000,1,1,""\nRETURN\n',
    };
    await route.fulfill({ status: bodies[path] === undefined ? 404 : 200, headers, body: bodies[path] ?? "" });
  });
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://timer.invalid/game/");
  await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
  await page.locator("#start-project").click();
  const countdown = page.locator('#console .line').filter({ hasText: /^Remaining \d+\.\d$/u });
  await countdown.waitFor();
  assert.match(await countdown.innerText(), /^Remaining \d+\.\d$/u);
  assert.ok(Number(await countdown.getAttribute("data-line-id")) > 0);
  const countdownColor = await page.waitForFunction(() => {
    const row = [...document.querySelectorAll("#console .line")]
      .find(candidate => candidate.isConnected && /^Remaining \d+\.\d$/u.test(candidate.textContent ?? ""));
    const span = row?.querySelector("span");
    if (!row || !span?.isConnected) return false;
    const color = getComputedStyle(span).color;
    return color === "rgb(255, 0, 0)" ? color : false;
  }, undefined, { polling: 25, timeout: 1_000 });
  assert.equal(await countdownColor.jsonValue(), "rgb(255, 0, 0)");
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent?.includes("saved") || document.querySelector("#status")?.dataset.notice?.includes("saved"));
  const savedRemaining = Number((await countdown.innerText()).split(" ")[1]);
  await page.waitForTimeout(250);
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  const loadedRemaining = Number((await countdown.innerText()).split(" ")[1]);
  assert.ok(Math.abs(loadedRemaining - savedRemaining) < 0.8, "quick load lost the saved countdown");
  assert.equal(await countdown.count(), 1, "quick load duplicated the countdown");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.waitForTimeout(250);
  const beforeReject = Number((await countdown.innerText()).split(" ")[1]);
  assert.equal(await page.locator("#command-input").evaluate(element => element.style.width), "200px");
  await page.locator("#command-input").fill("");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#command-input")?.title.includes("decimal integer"));
  assert.equal(await page.locator("#command-input").evaluate(element => element.style.width), "200px");
  const afterReject = Number((await countdown.innerText()).split(" ")[1]);
  assert.ok(afterReject <= beforeReject, "rejected input reset the countdown");
  await page.locator("#command-input").fill("  +004  ");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("expired=8"));
  assert.equal(await countdown.count(), 1, `manual countdown disappeared or expired countdown remained: ${await page.locator("#console").innerText()}`);
  const retained = await countdown.innerText();
  await page.waitForTimeout(150);
  assert.equal(await countdown.innerText(), retained, "completed countdown kept ticking");
  assert.equal(await page.locator("#console .line").evaluateAll(rows => rows.filter(row => row.textContent === "  +004  ").length), 1, "keyboard input spelling was not preserved exactly once");
  assert.ok((await page.locator("#console").textContent()).includes("manual=4"));
  assert.equal(await page.locator("#console .line").evaluateAll(rows => rows.filter(row => row.textContent === "expired").length), 1);
  await page.locator("#command-input").fill("");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("string=[]"));
  assert.equal(await countdown.count(), 1);
  assert.equal((await page.locator("#console").innerText()).includes("fallback"), false);
  await page.locator("#command-input").fill("-00023");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("done=-23"));
  assert.equal(await page.locator("#console .line").evaluateAll(rows => rows.filter(row => row.textContent === "-00023").length), 1);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const downloading = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const download = await downloading;
  await page.locator("#editor-replay-file").setInputFiles(await download.path());
  await page.waitForFunction(() => !document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying"));
  assert.equal(await page.locator("#editor-replay-status").textContent(), "Replay completed without divergence.");
  const replayRemaining = Number((await countdown.last().innerText()).split(" ")[1]);
  await page.waitForTimeout(250);
  assert.ok(Number((await countdown.last().innerText()).split(" ")[1]) < replayRemaining, "countdown did not resume after replay");

  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://timer.invalid/expiry/");
  await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("timeout-resumed"));
  assert.equal(await page.locator("#status").textContent(), "Running");
  assert.equal(await page.locator(".app").getAttribute("data-state"), "running");
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  assert.equal(await page.locator("#send-input").isDisabled(), true);

  await page.reload();
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  await page.evaluate(() => {
    const postMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (...args) {
      let packet;
      try {
        packet = TimerTest.decodePacket(new Uint8Array(args[0]?.packet));
      } catch {}
      if (packet?.request?.type !== "timeout") return postMessage.apply(this, args);
      globalThis.__timedInputTimeoutSent = true;
      globalThis.setTimeout(() => postMessage.apply(this, args), 800);
    };
  });
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://timer.invalid/race/");
  await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration !== undefined);
  const raceGeneration = await page.locator("#status").getAttribute("data-input-generation");
  await page.locator("#toolbar-select").click();
  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.waitForFunction(() => globalThis.__timedInputTimeoutSent === true);
  await page.waitForTimeout(50);
  const staleInput = await page.evaluate(() => ({
    generation: document.querySelector("#status")?.dataset.inputGeneration,
    inputDisabled: document.querySelector("#command-input")?.disabled,
    sendDisabled: document.querySelector("#send-input")?.disabled,
    choices: [...document.querySelectorAll("#console button.choice")].map((button) => button.disabled),
  }));
  assert.equal(staleInput.generation, undefined, JSON.stringify(staleInput));
  assert.equal(staleInput.inputDisabled, true, JSON.stringify(staleInput));
  assert.equal(staleInput.sendDisabled, true, JSON.stringify(staleInput));
  assert.ok(staleInput.choices.every(Boolean), JSON.stringify(staleInput));
  await page.waitForFunction((generation) => {
    const current = document.querySelector("#status")?.dataset.inputGeneration;
    return current !== undefined && current !== generation;
  }, raceGeneration);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const raceDownloadEvent = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const raceDownload = await raceDownloadEvent;
  const raceReplay = decode(gunzipSync(await readFile(await raceDownload.path())), { useBigInt64: true });
  assert.ok(raceReplay.steps.some((step) => step.input?.type === "timeout"), JSON.stringify(raceReplay.steps));
} catch (error) {
  console.error(await page?.evaluate(() => ({
    status: document.querySelector("#status")?.outerHTML,
    input: document.querySelector("#command-input")?.outerHTML,
    replay: document.querySelector("#editor-replay-status")?.textContent,
    output: document.querySelector("#console")?.textContent?.slice(-2000),
  })).catch(() => "page unavailable"));
  throw error;
} finally { await browser.close(); }
console.log("timed input browser ok");
