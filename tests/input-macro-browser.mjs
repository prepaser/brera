import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const html = await readFile("brera.html", "utf8");
const sources = {
  normal: "@SYSTEM_TITLE\nPRINTL ready\nINPUT\nPRINTFORML A={RESULT}\nINPUT\nPRINTFORML B={RESULT}\nINPUT\nPRINTFORML C={RESULT}\nINPUT\nRETURN\n",
  pause: "@SYSTEM_TITLE\nINPUT\nPRINTFORML A={RESULT}\nTWAIT 500,1\nINPUT\nPRINTFORML B={RESULT}\nINPUT\nRETURN\n",
  text: '@SYSTEM_TITLE\nINPUTS\nPRINTFORML value=[%RESULTS%]\nINPUT\nRETURN\n',
  one: '@SYSTEM_TITLE\nONEINPUTS\nPRINTFORML value=[%RESULTS%]\nINPUT\nRETURN\n',
  timed: '@SYSTEM_TITLE\nTINPUT 60000,7\nINPUT\nRETURN\n',
  slow: '@SYSTEM_TITLE\nPRINTL slow-ready\nRESULT = EXISTFILE("delay.dat")\nINPUT\nPRINTFORML slow={RESULT}\nRETURN\n',
  macroSlow: '@SYSTEM_TITLE\nINPUT\nRESULT = EXISTFILE("delay.dat")\nINPUT\nPRINTFORML macro={RESULT}\nRETURN\n',
};
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  let releaseSlowRequest;
  let slowRequestStarted;
  const slowGate = new Promise(resolve => { releaseSlowRequest = resolve; });
  const slowStarted = new Promise(resolve => { slowRequestStarted = resolve; });
  let releaseMacroSlowRequest;
  let macroSlowRequestStarted;
  const macroSlowGate = new Promise(resolve => { releaseMacroSlowRequest = resolve; });
  const macroSlowStarted = new Promise(resolve => { macroSlowRequestStarted = resolve; });
  await page.route("https://input.test/**", async route => {
    const url = new URL(route.request().url());
    if (url.pathname === "/brera.html") return route.fulfill({contentType: "text/html", body: html});
    if (route.request().method() === "PROPFIND") return route.fulfill({status: 405});
    const [, name, ...parts] = url.pathname.split("/");
    if (!sources[name]) return route.fulfill({status: 404});
    const path = parts.join("/");
    if (path === "") return route.fulfill({contentType: "text/html", body: '<a href=".brera-project.json">Index</a><a href="ERB/">ERB</a>' + (name === "slow" || name === "macroSlow" ? '<a href="delay.dat">delay.dat</a>' : '')});
    if (path === "ERB/") return route.fulfill({contentType: "text/html", body: '<a href="MAIN.ERB">MAIN.ERB</a>'});
    if (path === ".brera-project.json") return route.fulfill({json: {version: 1, files: ["ERB/MAIN.ERB", ...(name === "slow" || name === "macroSlow" ? ["delay.dat"] : [])]}});
    if (path === "ERB/MAIN.ERB") return route.fulfill({body: sources[name]});
    if (name === "slow" && path === "delay.dat") {
      slowRequestStarted();
      await slowGate;
      return route.fulfill({status: 404});
    }
    if (name === "macroSlow" && path === "delay.dat") {
      macroSlowRequestStarted();
      await macroSlowGate;
      return route.fulfill({status: 404});
    }
    return route.fulfill({status: 404});
  });
  await page.goto("https://input.test/brera.html");
  const waiting = () => page.waitForFunction(() => {
    const input = document.querySelector("#command-input");
    return input && !input.disabled && document.querySelector("#status")?.dataset.inputAccepted === "true";
  });
  const choose = async name => {
    if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill(`https://input.test/${name}/`);
    await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
    await page.locator("#start-project").click();
  };
  const open = async name => {
    await choose(name);
    await waiting();
  };
  const submit = async value => {
    await waiting();
    await page.evaluate(value => {
      document.querySelector("#command-input").value = value;
      document.querySelector("#input-line").requestSubmit();
    }, value);
  };
  const output = text => page.waitForFunction(text => document.querySelector("#console")?.textContent?.includes(text), text);
  const generation = () => page.locator("#status").getAttribute("data-input-generation");

  await open("normal");
  await page.locator("#command-input").evaluate(input => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "1\n2");
    input.dispatchEvent(new ClipboardEvent("paste", {clipboardData, bubbles: true, cancelable: true}));
  });
  assert.equal(await page.locator("#command-input").inputValue(), String.raw`1\n2`);
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await output("B=2");
  await waiting();
  assert.match(await page.locator("#console").textContent(), /A=1/);
  await submit(String.raw`bad\n9`);
  await waiting();
  assert.doesNotMatch(await page.locator("#console").textContent(), /C=9/);
  await submit("3");
  await output("C=3");
  await waiting();

  const beforeConfig = await generation();
  await submit("@CONFIG");
  await page.locator("#settings-panel").waitFor({state: "visible"});
  assert.equal(await generation(), beforeConfig);
  await page.locator("#open-settings").click();
  await submit("@UNKNOWN");
  assert.equal(await generation(), beforeConfig);
  assert.match(await page.locator("#status").getAttribute("data-notice"), /Unsupported/);
  await submit("@DEBUG");
  assert.match(await page.locator("#status").getAttribute("data-notice"), /Enable debug/);
  const downloadEvent = page.waitForEvent("download");
  await submit("@OUTPUTLOG");
  const download = await downloadEvent;
  assert.equal(download.suggestedFilename(), "emuera.log");
  assert.match(await readFile(await download.path(), "utf8"), /C=3/);
  await submit("@REBOOT");
  await waiting();
  assert.doesNotMatch(await page.locator("#console").textContent(), /A=1/);
  await submit(String.raw`(4\n)*2`);
  await output("B=4");
  await waiting();
  assert.doesNotMatch(await page.locator("#console").textContent(), /C=4/);

  await choose("slow");
  await Promise.race([slowStarted, page.waitForTimeout(10_000).then(() => { throw new Error("slow request did not start"); })]);
  await output("slow-ready");
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  releaseSlowRequest();
  await waiting();
  await submit("7");
  await output("slow=7");

  await open("pause");
  await submit(String.raw`1\n2`);
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputAccepted === "false");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("stopped at timed input"));
  await page.keyboard.press("Escape");
  await waiting();
  assert.doesNotMatch(await page.locator("#console").textContent(), /B=2/);
  await submit("3");
  await output("B=3");

  await open("macroSlow");
  await submit(String.raw`1\n2`);
  await Promise.race([macroSlowStarted, page.waitForTimeout(10_000).then(() => { throw new Error("macro slow request did not start"); })]);
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("#command-input").isDisabled(), true, "Escape keeps input blocked until the submitted macro step reaches its next wait");
  releaseMacroSlowRequest();
  await waiting();
  assert.doesNotMatch(await page.locator("#console").textContent(), /macro=/);
  await submit("3");
  await output("macro=3");

  await open("pause");
  await submit(String.raw`1\n2`);
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputAccepted === "false");
  await open("normal");
  assert.doesNotMatch(await page.locator("#console").textContent(), /A=2/);

  await open("timed");
  const timedGeneration = await generation();
  await submit("@CONFIG");
  assert.equal(await generation(), timedGeneration);
  assert.equal(await page.locator("#settings-panel").isHidden(), true);
  assert.match(await page.locator("#status").getAttribute("data-notice"), /timed input/);

  await open("text");
  await page.locator("#open-settings").click();
  await page.locator("#setting-keyboard-macros").uncheck();
  await page.locator("#open-settings").click();
  await submit(String.raw`literal\ntext`);
  await output(String.raw`value=[literal\ntext]`);
  await open("one");
  await page.locator("#open-settings").click();
  await page.locator("#setting-keyboard-macros").check();
  await page.locator("#open-settings").click();
  await submit("@QUIT");
  await output("value=[@]");
  assert.equal(await page.locator("#project-select").isHidden(), true);

  await submit("@QUIT");
  await page.locator("#project-select").waitFor({state: "visible"});
  assert.equal(await page.locator(".app").getAttribute("data-state"), "idle");
  await open("normal");
  const nativeGeneration = await generation();
  await page.evaluate(() => {
    globalThis.__BRERA_DESKTOP_NONCE__ = "quit-test";
    globalThis.quitCalls = 0;
    globalThis.breraDesktopQuit = async nonce => {
      if (nonce !== "quit-test") throw new Error("wrong nonce");
      globalThis.quitCalls++;
    };
  });
  await submit("@EXIT");
  await page.waitForFunction(() => globalThis.quitCalls === 1);
  assert.equal(await generation(), nativeGeneration);
  console.log("input macros and system commands browser ok");
} finally { await browser.close(); }
