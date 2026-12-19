import assert from "node:assert/strict";
import { decode } from "@msgpack/msgpack";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();

function installFixture(page, source = [
  "@SYSTEM_TITLE",
  'PRINTL "shortcut fixture"',
  "LOCAL = MOVETEXTBOX(10,5,200)",
  'SETTEXTBOX "1"',
  "INPUT",
  'PRINTFORML "value={RESULT}"',
  'SETTEXTBOX "3"',
  "INPUT",
  "RETURN",
  "",
].join("\n")) {
  return page.evaluate((source) => {
    const file = {
      kind: "file",
      name: "TEST.ERB",
      async getFile() {
        return new File([source], this.name, { lastModified: 1 });
      },
    };
    const root = {
      kind: "directory",
      name: "quick-shortcut-fixture",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async *entries() {
        yield [file.name, file];
      },
    };
    window.showDirectoryPicker = async () => root;
  }, source);
}

async function waitForStatus(page, expected) {
  await page.waitForFunction(
    (value) => document.querySelector("#status")?.textContent === value,
    expected,
    { timeout: 30_000 },
  );
}

async function setShortcut(page, selector, chord) {
  const control = page.locator(selector);
  await control.focus();
  await page.keyboard.press(chord);
  await page.waitForFunction(
    (id) => Boolean(document.querySelector(id)?.value),
    selector,
  );
  return control.inputValue();
}

try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await installFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");

  const save = page.locator("#setting-quick-save-shortcut");
  const load = page.locator("#setting-quick-load-shortcut");
  await page.locator("#open-settings").click();
  assert.equal(await save.isEnabled(), true);
  assert.equal(await load.isEnabled(), true);
  assert.equal(await save.inputValue(), "F8");
  assert.equal(await load.inputValue(), "F9");
  await page.locator("#setting-quick-save-mode").selectOption("browser");
  await page.locator("#open-settings").click();
  await page.locator("#command-input").focus();
  assert.equal(await page.locator("#command-input").evaluate(input => {
    const event = new KeyboardEvent("keydown", { key: "F5", code: "F5", bubbles: true, cancelable: true });
    input.dispatchEvent(event);
    return event.defaultPrevented;
  }), false, "default shortcuts must leave F5 refresh available");
  await page.locator("#command-input").fill("42");
  await page.keyboard.press("F8");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));
  assert.equal(await page.locator("#command-input").evaluate(input => document.activeElement === input), true, "quick save must restore command input focus");
  await page.locator("#command-input").fill("2");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await waitForStatus(page, "Waiting input");
  assert.match(await page.locator("#console").innerText(), /value=2/);
  assert.equal(await page.locator("#command-input").inputValue(), "3");
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick loaded"));
  assert.equal(await page.locator("#command-input").evaluate(input => document.activeElement === input), true, "quick load must restore command input focus");
  assert.doesNotMatch(await page.locator("#console").innerText(), /value=2/);

  assert.equal(await page.locator("#command-input").inputValue(), "42");
  assert.deepEqual(await page.locator("#command-input").evaluate(input => [input.style.position, input.style.width]), ["fixed", "200px"]);

  const waitPage = await browser.newPage();
  await waitPage.goto(new URL("../brera.html", import.meta.url).href);
  await installFixture(waitPage, ["@SYSTEM_TITLE", "PRINTL before wait", "WAIT", "PRINTL after wait", "INPUT", "RETURN", ""].join("\n"));
  await waitPage.locator("#select-folder").click();
  await waitPage.locator("#start-project").click();
  await waitForStatus(waitPage, "Waiting input");
  await waitPage.locator("#command-input").focus();
  await waitPage.keyboard.press("F9");
  await waitForStatus(waitPage, "No quick save");
  assert.equal(await waitPage.locator("#command-input").evaluate(input => document.activeElement === input), true, "missing quick saves must leave keyboard input usable");
  await waitPage.keyboard.press("F8");
  await waitPage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));
  await waitPage.keyboard.press("Enter");
  await waitPage.waitForFunction(() => document.querySelector("#console")?.innerText.includes("after wait"));
  await waitPage.keyboard.press("F9");
  await waitPage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick loaded"));
  assert.doesNotMatch(await waitPage.locator("#console").innerText(), /after wait/);
  await waitPage.keyboard.press("Enter");
  await waitPage.waitForFunction(() => document.querySelector("#console")?.innerText.includes("after wait"));
  await waitPage.close();

  const restorePage = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  await restorePage.goto(new URL("../brera.html", import.meta.url).href);
  await installFixture(
    restorePage,
    ["@SYSTEM_TITLE", "INPUT", "DRAWLINE", "INPUT", "RETURN", ""].join("\n"),
  );
  await restorePage.locator("#select-folder").click();
  await restorePage.locator("#start-project").click();
  await waitForStatus(restorePage, "Waiting input");
  await restorePage.locator("#open-settings").click();
  await restorePage.locator("#setting-quick-save-mode").selectOption("browser");
  await restorePage.locator("#open-settings").click();
  const initialColumns = await restorePage.locator("#console").evaluate((element) => Number(element.dataset.consoleColumns));
  await restorePage.locator("#console").evaluate((element) => { element.style.width = "320px"; });
  await restorePage.waitForFunction((columns) => Number(document.querySelector("#console")?.dataset.consoleColumns) < columns, initialColumns);
  const firstGeneration = await restorePage.locator("#status").getAttribute("data-input-generation");
  assert.ok(firstGeneration);
  await restorePage.locator("#command-input").fill("0");
  await restorePage.locator("#input-line").evaluate((form) => form.requestSubmit());
  await restorePage.waitForFunction((generation) => {
    const status = document.querySelector("#status");
    return status?.textContent === "Waiting input" && status.dataset.inputGeneration !== generation;
  }, firstGeneration);
  const narrowColumns = await restorePage.locator("#console").evaluate((element) => Number(element.dataset.consoleColumns));
  await restorePage.locator("#quick-save").click();
  await restorePage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));
  await restorePage.locator("#console").evaluate((element) => { element.style.width = "1024px"; });
  await restorePage.waitForFunction((columns) => Number(document.querySelector("#console")?.dataset.consoleColumns) > columns, narrowColumns);
  const wideColumns = await restorePage.locator("#console").evaluate((element) => Number(element.dataset.consoleColumns));
  await restorePage.locator("#quick-load").click();
  await restorePage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick loaded"));
  await restorePage.evaluate(() => {
    const put = IDBObjectStore.prototype.put;
    globalThis.__quickRestoreCapture = null;
    IDBObjectStore.prototype.put = function (...args) {
      if (this.name === "quick-saves" && args[0] instanceof Uint8Array) {
        globalThis.__quickRestoreCapture = args[0].slice();
      }
      return put.apply(this, args);
    };
  });
  await restorePage.locator("#quick-save").click();
  await restorePage.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));
  const restoredSave = await restorePage.evaluate(() => globalThis.__quickRestoreCapture);
  assert.ok(restoredSave instanceof Uint8Array, "captured restored quick-save continuation");
  const restoredEnvelope = decode(restoredSave);
  assert.equal(restoredEnvelope.kind, "brera-quick-continuation");
  assert.equal(restoredEnvelope.version, 1);
  assert.match(restoredEnvelope.scope, /^[a-f0-9]{64}$/);
  assert.equal(restoredEnvelope.console.columns, wideColumns, "quick load kept the live viewport columns");
  await restorePage.close();
  await page.locator("#open-settings").click();

  const saveLabel = await setShortcut(page, "#setting-quick-save-shortcut", "Control+Shift+S");
  assert.match(saveLabel, /Ctrl.*Shift.*S/i);

  await load.focus();
  await page.keyboard.press("Control+Shift+S");
  await page.waitForTimeout(100);
  assert.equal(await load.inputValue(), "F9");
  assert.match(await page.locator("#quick-shortcut-status").textContent(), /already|used|duplicate/i);

  await load.focus();
  await page.keyboard.press("Escape");
  assert.equal(await load.inputValue(), "F9");

  const loadLabel = await setShortcut(page, "#setting-quick-load-shortcut", "Control+Shift+L");
  assert.match(loadLabel, /Ctrl.*Shift.*L/i);

  await save.focus();
  await page.keyboard.press("Escape");
  assert.equal(await save.inputValue(), saveLabel);
  await save.focus();
  await page.keyboard.press("Delete");
  await page.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.value === "");

  await save.focus();
  await page.keyboard.press("Control+Shift+S");
  await page.waitForFunction(() => /Ctrl.*Shift.*S/i.test(document.querySelector("#setting-quick-save-shortcut")?.value ?? ""));
  await page.locator("#setting-quick-save-mode").selectOption("browser");

  await page.waitForTimeout(100);
  await page.reload();
  await page.locator("#open-settings").click();
  await page.waitForFunction(() => /Ctrl.*Shift.*S/i.test(document.querySelector("#setting-quick-save-shortcut")?.value ?? ""));
  await page.waitForFunction(() => /Ctrl.*Shift.*L/i.test(document.querySelector("#setting-quick-load-shortcut")?.value ?? ""));
  assert.equal(await page.locator("#setting-quick-save-mode").inputValue(), "browser");
  await page.locator("#open-settings").click();

  await installFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.evaluate(() => {
    const saveButton = document.querySelector("#quick-save");
    const loadButton = document.querySelector("#quick-load");
    let saves = 0;
    let loads = 0;
    saveButton?.addEventListener("click", () => { saves += 1; });
    loadButton?.addEventListener("click", () => { loads += 1; });
    globalThis.__quickShortcutClicks = () => ({ saves, loads });
  });

  // The command input is allowed to receive gameplay shortcuts.
  await page.keyboard.press("Control+Shift+S");
  await page.waitForFunction(() => globalThis.__quickShortcutClicks?.().saves === 1);
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));

  await page.locator("#command-input").fill("3");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Waiting input");
  assert.match(await page.locator("#console").innerText(), /value=3/);

  await page.keyboard.press("Control+Shift+L");
  await page.waitForFunction(() => globalThis.__quickShortcutClicks?.().loads === 1);
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick loaded"));
  assert.doesNotMatch(await page.locator("#console").innerText(), /value=3/);

  const guarded = await page.evaluate(() => {
    const button = document.querySelector("#quick-save");
    const before = globalThis.__quickShortcutClicks();
    const dispatch = (options) => {
      const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, code: "KeyS", key: "S", ctrlKey: true, shiftKey: true, ...options });
      document.body.dispatchEvent(event);
      document.body.dispatchEvent(new KeyboardEvent("keyup", { bubbles: true, code: "KeyS", key: "S" }));
      return event.defaultPrevented;
    };
    button.disabled = true;
    const busyPrevented = dispatch({});
    button.disabled = false;
    dispatch({ isComposing: true });
    dispatch({ repeat: true });
    return { before, after: globalThis.__quickShortcutClicks(), busyPrevented };
  });
  assert.equal(guarded.busyPrevented, true, "unavailable shortcuts must not fall through to browser actions");
  assert.deepEqual(guarded.after, guarded.before, "busy, IME, and repeated events must not trigger quick actions");

  // Settings, editor, and the project selector must not invoke gameplay shortcuts.
  const beforeBlocked = await page.evaluate(() => globalThis.__quickShortcutClicks());
  await page.locator("#open-settings").click();
  await page.locator("#open-settings").focus();
  await page.keyboard.press("Control+Shift+S");
  assert.deepEqual(await page.evaluate(() => globalThis.__quickShortcutClicks()), beforeBlocked);
  await page.locator("#open-settings").click();

  await page.locator("#open-editor").click();
  await page.locator("#editor-panel").focus();
  await page.keyboard.press("Control+Shift+S");
  assert.deepEqual(await page.evaluate(() => globalThis.__quickShortcutClicks()), beforeBlocked);
  await page.locator("#close-editor").click();

  await page.locator("#toolbar-select").click();
  await page.locator("#project-select").focus();
  await page.keyboard.press("Control+Shift+S");
  assert.deepEqual(await page.evaluate(() => globalThis.__quickShortcutClicks()), beforeBlocked);
  await page.keyboard.press("Escape");

  // A held function key used for recording must not leak its repeat into gameplay.
  await page.locator("#open-settings").click();
  await save.focus();
  await page.keyboard.down("F6");
  assert.equal(await save.inputValue(), "F6");
  const repeatPrevented = await page.evaluate(() => {
    const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, code: "F6", key: "F6", repeat: true });
    document.activeElement.dispatchEvent(event);
    return event.defaultPrevented;
  });
  assert.equal(repeatPrevented, true, "recording must consume held-key repeats even after the field loses focus");
  await page.keyboard.down("F6");
  await page.waitForTimeout(100);
  assert.deepEqual(await page.evaluate(() => globalThis.__quickShortcutClicks()), beforeBlocked);
  await page.keyboard.up("F6");

  async function installSettingsBridge(target, values, nonce, read = key => values.get(key) ?? "") {
    let epoch = 0;
    const versions = new Map();
    const accept = (key, nextEpoch, sequence) => {
      const current = versions.get(key) ?? { epoch: 0, sequence: 0 };
      if (nextEpoch < current.epoch || nextEpoch === current.epoch && sequence <= current.sequence) return false;
      versions.set(key, { epoch: nextEpoch, sequence });
      return true;
    };
    await target.exposeFunction("shortcutNativeBegin", () => ++epoch);
    await target.exposeFunction("shortcutNativeRead", read);
    await target.exposeFunction("shortcutNativeWrite", (key, value, nextEpoch, sequence) => {
      if (accept(key, nextEpoch, sequence)) values.set(key, value);
    });
    await target.exposeFunction("shortcutNativeCompare", (key, expected, value, nextEpoch, sequence) => {
      if ((values.get(key) ?? "") !== expected || !accept(key, nextEpoch, sequence)) return false;
      values.set(key, value);
      return true;
    });
    await target.addInitScript((value) => {
      globalThis.__BRERA_DESKTOP_NONCE__ = value;
      globalThis.breraDesktopBeginSettingsWriter = () => globalThis.shortcutNativeBegin();
      globalThis.breraDesktopReadSettings = key => globalThis.shortcutNativeRead(key);
      globalThis.breraDesktopWriteSettings = (key, data, nextEpoch, sequence) => globalThis.shortcutNativeWrite(key, data, nextEpoch, sequence);
      globalThis.breraDesktopCompareSettings = (key, expected, data, nextEpoch, sequence) => globalThis.shortcutNativeCompare(key, expected, data, nextEpoch, sequence);
    }, nonce);
  }

  const nativeValues = new Map();
  const nativePage = await browser.newPage();
  await installSettingsBridge(nativePage, nativeValues, "shortcut-test");
  await nativePage.goto(new URL("../brera.html", import.meta.url).href);
  await nativePage.locator("#open-settings").click();
  await nativePage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.disabled === false);
  assert.equal(await nativePage.locator("#setting-quick-save-shortcut").inputValue(), "F8");
  assert.equal(await nativePage.locator("#setting-quick-load-shortcut").inputValue(), "F9");
  await setShortcut(nativePage, "#setting-quick-save-shortcut", "F7");
  await setShortcut(nativePage, "#setting-quick-load-shortcut", "F8");
  await nativePage.waitForFunction(async () => {
    const value = await globalThis.breraDesktopReadSettings("quick-shortcuts");
    return value && JSON.parse(value).load?.code === "F8";
  });
  await nativePage.reload();
  await nativePage.locator("#open-settings").click();
  await nativePage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.value === "F7");
  assert.equal(await nativePage.locator("#setting-quick-load-shortcut").inputValue(), "F8");
  const saved = JSON.parse(nativeValues.get("quick-shortcuts"));
  nativeValues.set("quick-shortcuts", JSON.stringify({ save: saved.save, load: saved.save }));
  await nativePage.reload();
  await nativePage.locator("#open-settings").click();
  await nativePage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.value === "F7");
  assert.equal(await nativePage.locator("#setting-quick-load-shortcut").inputValue(), "", "duplicate stored bindings must not execute both actions");
  nativeValues.set("quick-shortcuts", JSON.stringify({ save: null, load: null }));
  await nativePage.reload();
  await nativePage.locator("#open-settings").click();
  await nativePage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.disabled === false);
  assert.equal(await nativePage.locator("#setting-quick-save-shortcut").inputValue(), "", "an explicitly cleared shortcut must stay cleared");
  assert.equal(await nativePage.locator("#setting-quick-load-shortcut").inputValue(), "");
  nativeValues.set("quick-shortcuts", JSON.stringify({ load: { ...saved.load, code: "F8" } }));
  await nativePage.reload();
  await nativePage.locator("#open-settings").click();
  await nativePage.waitForFunction(() => document.querySelector("#setting-quick-load-shortcut")?.value === "F8");
  assert.equal(await nativePage.locator("#setting-quick-save-shortcut").inputValue(), "", "a default must not override an existing custom binding");

  const retryValues = new Map([["quick-shortcuts", JSON.stringify({
    save: { code: "F8", ctrl: false, alt: false, shift: false, meta: false },
    load: { code: "F6", ctrl: false, alt: false, shift: false, meta: false },
  })]]);
  let failShortcutRead = true;
  const retryPage = await browser.newPage();
  await installSettingsBridge(retryPage, retryValues, "shortcut-retry-test", key => {
    if (key === "quick-shortcuts" && failShortcutRead) {
      failShortcutRead = false;
      throw new Error("transient settings read failure");
    }
    return retryValues.get(key) ?? "";
  });
  await retryPage.goto(new URL("../brera.html", import.meta.url).href);
  await retryPage.locator("#open-settings").click();
  await retryPage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.disabled === false);
  await setShortcut(retryPage, "#setting-quick-save-shortcut", "F7");
  await retryPage.waitForFunction(async () => {
    const value = await globalThis.breraDesktopReadSettings("quick-shortcuts");
    return value && JSON.parse(value).save?.code === "F7";
  });
  const retried = JSON.parse(retryValues.get("quick-shortcuts"));
  assert.equal(retried.save.code, "F7");
  assert.equal(retried.load.code, "F6", "retry must preserve the unread shortcut");
  await retryPage.close();

  async function stalePages(context, read, setup = async () => {}) {
    const pages = await Promise.all(Array.from({ length: 4 }, () => context.newPage()));
    for (const target of pages) {
      await setup(target);
      await target.goto(new URL("../brera.html", import.meta.url).href);
      await target.locator("#open-settings").click();
      await target.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.disabled === false);
    }
    const [first, second, conflict, freed] = pages;
    await setShortcut(first, "#setting-quick-save-shortcut", "F7");
    await read(first, "F7", "F9");
    await setShortcut(second, "#setting-quick-load-shortcut", "F6");
    await read(second, "F7", "F6");
    await conflict.locator("#setting-quick-load-shortcut").focus();
    await conflict.keyboard.press("F7");
    await conflict.waitForFunction(() => /already/i.test(document.querySelector("#quick-shortcut-status")?.textContent ?? ""));
    await read(conflict, "F7", "F6");
    await setShortcut(freed, "#setting-quick-load-shortcut", "F8");
    await read(freed, "F7", "F8");
    await freed.reload();
    await freed.locator("#open-settings").click();
    await freed.waitForFunction(() => document.querySelector("#setting-quick-load-shortcut")?.value === "F8");
    assert.equal(await freed.locator("#setting-quick-save-shortcut").inputValue(), "F7");
  }

  async function readBrowserShortcuts(target, saveCode, loadCode) {
    await target.waitForFunction(async ([save, load]) => {
      const value = await new Promise((resolve, reject) => {
        const request = indexedDB.open("brera-settings", 1);
        request.onerror = () => reject(request.error);
        request.onsuccess = () => {
          const db = request.result;
          const transaction = db.transaction("settings", "readonly");
          const get = transaction.objectStore("settings").get("quick-shortcuts");
          get.onsuccess = () => resolve(get.result);
          get.onerror = () => reject(get.error);
          transaction.oncomplete = () => db.close();
        };
      });
      return value?.save?.code === save && value?.load?.code === load;
    }, [saveCode, loadCode]);
  }

  const shared = await browser.newContext();
  await stalePages(shared, readBrowserShortcuts);
  await shared.close();

  const rapid = await browser.newContext();
  const rapidPage = await rapid.newPage();
  await rapidPage.goto(new URL("../brera.html", import.meta.url).href);
  await rapidPage.locator("#open-settings").click();
  await rapidPage.waitForFunction(() => document.querySelector("#setting-quick-save-shortcut")?.disabled === false);
  await rapidPage.evaluate(() => {
    for (const [action, code] of [["save", "F7"], ["load", "F6"], ["save", "F5"]]) {
      const input = document.querySelector(`#setting-quick-${action}-shortcut`);
      input.focus();
      input.dispatchEvent(new KeyboardEvent("keydown", { key: code, code, bubbles: true, cancelable: true }));
      document.dispatchEvent(new KeyboardEvent("keyup", { key: code, code, bubbles: true }));
    }
  });
  await readBrowserShortcuts(rapidPage, "F5", "F6");
  await rapid.close();

  const sharedNative = new Map();
  const nativeContext = await browser.newContext();
  await stalePages(nativeContext, async (target, save, load) => {
    await target.waitForFunction(async ([saveCode, loadCode]) => {
      const value = await globalThis.breraDesktopReadSettings("quick-shortcuts");
      const shortcuts = value && JSON.parse(value);
      return shortcuts?.save?.code === saveCode && shortcuts?.load?.code === loadCode;
    }, [save, load]);
  }, target => installSettingsBridge(target, sharedNative, "shortcut-shared-test"));
  await nativeContext.close();
} finally {
  await browser.close();
}

console.log("quick shortcut browser ok");
