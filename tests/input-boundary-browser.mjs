import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const open = async (source, extraFiles = []) => {
    const page = await browser.newPage();
    await page.goto(new URL("../brera.html", import.meta.url).href);
    await page.evaluate(({ source, extraFiles }) => {
      const files = new Map([["TEST.ERB", source], ...extraFiles].map(([name, text]) => [name, {
        kind: "file", name,
        async getFile() { return new File([text], this.name, { lastModified: 1 }); },
      }]));
      window.showDirectoryPicker = async () => ({
        kind: "directory", name: "input-boundary",
        async getFileHandle(name) {
          if (files.has(name)) return files.get(name);
          throw new DOMException("missing", "NotFoundError");
        },
        async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield* files; },
      });
    }, { source, extraFiles });
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    return page;
  };
  const waitKind = (page, kind) => page.waitForFunction((kind) =>
    document.querySelector("#status")?.dataset.inputKind === kind, kind);
  const settle = (page) => page.evaluate(() => new Promise((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(resolve))));

  const redrawPage = await open('@SYSTEM_TITLE\nREDRAW 0\nPRINTBUTTON "PICK",7\nPRINTL\nBINPUT\nREDRAW 1\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n');
  const pick = redrawPage.locator("#console button").filter({ hasText: "PICK" });
  await pick.click({ timeout: 10_000 });
  await redrawPage.waitForFunction(() => document.querySelector("#console").textContent.includes("result=7"));
  assert.equal(await pick.isDisabled(), true);
  await redrawPage.close();

  const waitPage = await open("@SYSTEM_TITLE\nPRINTL continue\nWAIT\nINPUTMOUSEKEY 0\nPRINTFORML received={RESULT:0}\nINPUT\nRETURN\n");
  await waitKind(waitPage, "enterKey");
  await waitPage.locator("#console").click({ position: { x: 10, y: 10 } });
  await waitKind(waitPage, "primitiveMouseKey");
  await settle(waitPage);
  assert.doesNotMatch(await waitPage.locator("#console").innerText(), /received=/);
  await waitPage.locator("#console").click({ position: { x: 10, y: 10 } });
  await waitKind(waitPage, "integer");
  assert.match(await waitPage.locator("#console").innerText(), /received=1/);
  await waitPage.close();

  const namePage = await open('@SYSTEM_TITLE\nINPUTS "Player"\nPRINTFORML name=%RESULTS%\nPRINTBUTTON "Keep", "yes"\nINPUTS\nPRINTFORML confirm=%RESULTS%\nINPUT\nRETURN\n');
  const nameConsole = namePage.locator("#console");
  const clickBlank = () => nameConsole.click({ position: { x: 10, y: 10 } });
  await waitKind(namePage, "string");
  const gutter = await nameConsole.evaluate(el => el.offsetWidth > el.clientWidth ? el.clientWidth : null);
  if (gutter !== null) {
    await nameConsole.click({ position: { x: gutter, y: 10 } });
    await settle(namePage);
    assert.doesNotMatch(await nameConsole.innerText(), /name=Player/);
  }
  await clickBlank();
  await namePage.waitForFunction(() => document.querySelector("#console").textContent.includes("name=Player"));
  await namePage.locator("#open-settings").click();
  await namePage.locator("#setting-click-empty-string").uncheck();
  await namePage.locator("#open-settings").click();
  await clickBlank();
  await namePage.locator("button.console-choice").click();
  await waitKind(namePage, "integer");
  assert.match(await nameConsole.innerText(), /confirm=yes/);
  await namePage.close();

  const primitivePage = await open("@SYSTEM_TITLE\nINPUTMOUSEKEY 0\nPRINTFORML received={RESULT:0}\nWAIT\nPRINTL next wait consumed\nINPUT\nRETURN\n");
  await waitKind(primitivePage, "primitiveMouseKey");
  const box = await primitivePage.locator("#console").boundingBox();
  await primitivePage.mouse.move(box.x + 10, box.y + 10);
  await primitivePage.mouse.down();
  await waitKind(primitivePage, "enterKey");
  await primitivePage.mouse.up();
  await settle(primitivePage);
  assert.equal(await primitivePage.locator("#status").getAttribute("data-input-kind"), "enterKey");
  assert.doesNotMatch(await primitivePage.locator("#console").innerText(), /next wait consumed/);
  await primitivePage.locator("#console").click({ position: { x: 10, y: 10 } });
  await waitKind(primitivePage, "integer");
  await primitivePage.close();

  const hotkeyPage = await open(
    "@SYSTEM_TITLE\nINPUT\n$KEY\nINPUTMOUSEKEY 0\nPRINTFORML key={RESULT:1}\nIF RESULT:1 != 68\nGOTO KEY\nENDIF\nINPUT\nRETURN\n",
    [["HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN -1\n"], ["_Config.csv", "UseKeyMacro:YES\n"]],
  );
  await waitKind(hotkeyPage, "integer");
  await hotkeyPage.locator("#command-input").evaluate((input) => input.blur());
  await hotkeyPage.keyboard.press("Control+d");
  await hotkeyPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
  await hotkeyPage.locator("#command-input").fill("1");
  await hotkeyPage.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitKind(hotkeyPage, "primitiveMouseKey");
  await hotkeyPage.locator("#command-input").evaluate((input) => input.blur());
  await hotkeyPage.keyboard.down("Control");
  await hotkeyPage.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("key=17"));
  await waitKind(hotkeyPage, "primitiveMouseKey");
  await hotkeyPage.evaluate(() => window.addEventListener("keydown", (event) => {
    if (event.key === "d" && event.ctrlKey) globalThis.primitiveKeyConsumed = event.defaultPrevented;
  }));
  await hotkeyPage.keyboard.press("d");
  await hotkeyPage.keyboard.up("Control");
  await waitKind(hotkeyPage, "integer");
  assert.match(await hotkeyPage.locator("#console").innerText(), /key=68/);
  assert.equal(await hotkeyPage.evaluate(() => globalThis.primitiveKeyConsumed), true);
  await hotkeyPage.locator("#command-input").evaluate((input) => input.blur());
  await hotkeyPage.keyboard.press("Control+d");
  await hotkeyPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys off");
  await hotkeyPage.close();

  const choicePage = await open('@SYSTEM_TITLE\nPRINTBUTTON "choice", 7\nINPUT\nPRINTFORML first={RESULT}\nINPUT\nRETURN\n');
  await waitKind(choicePage, "integer");
  await choicePage.locator("#command-input").fill("3");
  await choicePage.locator("button.console-choice").click();
  await choicePage.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("first=7"));
  await waitKind(choicePage, "integer");
  assert.equal(await choicePage.locator("#command-input").inputValue(), "");
  await choicePage.close();

  const handledPage = await open(
    '@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(1)\nINPUT\nSETTEXTBOX "preset"\nINPUTS\nRETURN\n',
    [["HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN 9\n"], ["emuera.config", "UseKeyMacro:YES\n"]],
  );
  await waitKind(handledPage, "integer");
  await handledPage.locator("#command-input").blur();
  await handledPage.keyboard.press("Control+d");
  await handledPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
  await handledPage.locator("#command-input").blur();
  await handledPage.keyboard.press("a");
  await waitKind(handledPage, "string");
  assert.equal(await handledPage.locator("#command-input").inputValue(), "preset");
  await handledPage.close();

  const invalidMacroPage = await open("@SYSTEM_TITLE\nINPUTS\nRETURN\n");
  await waitKind(invalidMacroPage, "string");
  await invalidMacroPage.locator("#setting-keyboard-macros").evaluate((element) => { element.checked = true; });
  await invalidMacroPage.locator("#command-input").fill("(abc");
  await invalidMacroPage.locator("#input-line").evaluate((form) => form.requestSubmit());
  await invalidMacroPage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("unmatched"));
  assert.equal(await invalidMacroPage.locator("#command-input").inputValue(), "(abc");
  await invalidMacroPage.close();

  const policyPage = await open("@SYSTEM_TITLE\nINPUT\nRETURN\n", [["emuera.config", "UseKeyMacro:YES\n"]]);
  await waitKind(policyPage, "integer");
  await policyPage.locator("#setting-keyboard-macros").evaluate((element) => {
    element.checked = true;
    element.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await policyPage.evaluate(() => {
    globalThis.testUseMacros = false;
    window.showDirectoryPicker = async () => {
      const files = new Map(Object.entries({
        "TEST.ERB": "@SYSTEM_TITLE\nINPUT\nRETURN\n",
        "emuera.config": `UseKeyMacro:${globalThis.testUseMacros ? "YES" : "NO"}\n`,
      }).map(([name, text]) => [name, { kind: "file", name, async getFile() { return new File([text], name, { lastModified: 1 }); } }]));
      return {
        kind: "directory", name: "input-policy",
        async getFileHandle(name) { if (files.has(name)) return files.get(name); throw new DOMException("missing", "NotFoundError"); },
        async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield* files; },
      };
    };
  });
  await policyPage.locator("#toolbar-select").click();
  await policyPage.locator("#select-folder").click();
  await policyPage.locator("#start-project").click();
  await policyPage.waitForFunction(() => document.querySelector("#setting-keyboard-macros")?.disabled);
  assert.equal(await policyPage.locator("#setting-keyboard-macros").isChecked(), true);
  await policyPage.locator("#open-settings").click();
  await policyPage.locator("#setting-max-console-lines").fill("2100");
  await policyPage.locator("#setting-max-console-lines").blur();
  await policyPage.locator("#open-settings").click();
  await policyPage.evaluate(() => { globalThis.testUseMacros = true; });
  await policyPage.locator("#toolbar-select").click();
  await policyPage.locator("#select-folder").click();
  await policyPage.locator("#start-project").click();
  await policyPage.waitForFunction(() => !document.querySelector("#setting-keyboard-macros")?.disabled);
  assert.equal(await policyPage.locator("#setting-keyboard-macros").isChecked(), true);
  await policyPage.reload();
  await policyPage.waitForFunction(() => document.querySelector("#setting-max-console-lines")?.value === "2100");
  assert.equal(await policyPage.locator("#setting-keyboard-macros").isChecked(), true);
  await policyPage.close();

  const timedPage = await open("@SYSTEM_TITLE\nINPUT\nTWAIT 1,1\nPRINTL elapsed\nINPUT\nRETURN\n");
  await waitKind(timedPage, "integer");
  await timedPage.locator("#open-editor").click();
  await timedPage.locator("#editor-tab-diagnostics-btn").click();
  await timedPage.locator("#editor-replay-record").click();
  await timedPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await timedPage.locator("#close-editor").click();
  await timedPage.evaluate(() => document.fonts.ready);
  await settle(timedPage);
  await timedPage.evaluate(() => {
    const subtle = crypto.subtle;
    const original = subtle.digest.bind(subtle);
    const decoder = new TextDecoder();
    let blocked = false;
    Object.defineProperty(subtle, "digest", {
      configurable: true,
      value: (algorithm, data) => {
        const bytes = data instanceof ArrayBuffer
          ? new Uint8Array(data)
          : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        if (!blocked && decoder.decode(bytes.subarray(0, 128)).includes("brera-runtime-snapshot")) {
          blocked = true;
          globalThis.replayDigestBlockedAt = performance.now();
          return new Promise((resolve, reject) => {
            globalThis.releaseReplayDigest = () => {
              Object.defineProperty(subtle, "digest", { configurable: true, value: original });
              globalThis.replayDigestReleasedAt = performance.now();
              original(algorithm, data).then(resolve, reject);
            };
          });
        }
        return original(algorithm, data);
      },
    });
  });
  await timedPage.locator("#command-input").fill("1");
  await timedPage.locator("#input-line").evaluate((form) => form.requestSubmit());
  await timedPage.waitForFunction(() => typeof globalThis.releaseReplayDigest === "function");
  await timedPage.waitForTimeout(120);
  assert.doesNotMatch(await timedPage.locator("#console").innerText(), /elapsed/);
  assert.ok(await timedPage.evaluate(() => performance.now() - globalThis.replayDigestBlockedAt >= 100));
  await timedPage.evaluate(() => globalThis.releaseReplayDigest());
  await timedPage.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("elapsed"));
  assert.ok(await timedPage.evaluate(() => performance.now() - globalThis.replayDigestReleasedAt < 2_000));
  await waitKind(timedPage, "integer");
  await timedPage.locator("#open-editor").click();
  await timedPage.locator("#editor-tab-diagnostics-btn").click();
  const downloading = timedPage.waitForEvent("download");
  await timedPage.locator("#editor-replay-export").click();
  const replay = await downloading;
  const path = "build/runtime/input-boundary.brera-replay";
  await replay.saveAs(path);
  await timedPage.locator("#editor-replay-file").setInputFiles(path);
  await timedPage.waitForFunction(() => !document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying "));
  assert.equal(await timedPage.locator("#editor-replay-status").textContent(), "Replay completed without divergence.");
  await timedPage.close();
} finally {
  await browser.close();
}
console.log("input gesture and timed replay boundaries ok");
