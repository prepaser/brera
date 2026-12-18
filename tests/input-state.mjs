import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/input-state-test.js";
await build({
  stdin: {
    contents: 'export { InputState } from "./web/runtime/input-state.ts"; export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts";',
    resolveDir: process.cwd(),
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraInputTest",
  platform: "browser",
  target: "chrome120",
});

const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 500, height: 300 } });
  await page.setContent(
    '<button id="settings">Settings</button><input id="editor-input"><div id="editor-separator" role="separator" tabindex="0"></div><pre id="breakpoint-gutter" role="button" tabindex="0"></pre><main id="console" style="position:absolute;left:40px;top:30px;width:300px;height:180px;border:3px solid transparent"><button class="console-choice" data-input="122" data-input-type="int">Pharmacy</button><button class="console-choice disabled-choice" data-input="123" data-input-type="int" disabled>Disabled</button></main>',
  );
  await page.addScriptTag({ path: script });
  await page.evaluate(() => {
    globalThis.primitiveInputs = [];
    globalThis.hotkeyInputs = [];
    globalThis.customControlKeys = [];
    document.querySelector("#editor-separator").addEventListener("keydown", (event) => {
      customControlKeys.push(event.key);
    });
    document.querySelector("#breakpoint-gutter").addEventListener("keydown", (event) => {
      customControlKeys.push(event.key);
    });
    globalThis.inputState = new BreraInputTest.InputState(
      window,
      document.querySelector("#console"),
      (input) => primitiveInputs.push(input),
      (keyData) => {
        hotkeyInputs.push(keyData);
        return true;
      },
    );
  });

  await page.keyboard.down("Shift");
  await page.keyboard.down("Enter");
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.keyState(13, false),
      inputState.keyState(13, true),
      inputState.keyState(13, true),
    ]),
    [1, 1, 0],
  );
  await page.keyboard.up("Enter");
  await page.keyboard.up("Shift");
  assert.equal(await page.evaluate(() => inputState.keyState(13, false)), 0);
  assert.deepEqual(
    await page.evaluate(() => {
      const input = primitiveInputs.find((value) => value.eventType === 3 && value.value === 13);
      return [input.eventType, input.value, input.x];
    }),
    [3, 13, 0x1000d],
  );
  await page.keyboard.press("Control+d");
  assert.equal(await page.evaluate(() => hotkeyInputs.at(-1)), 0x20044);

  for (const [left, right, generic, leftCode, rightCode] of [
    ["ShiftLeft", "ShiftRight", 0x10, 0xa0, 0xa1],
    ["ControlLeft", "ControlRight", 0x11, 0xa2, 0xa3],
    ["AltLeft", "AltRight", 0x12, 0xa4, 0xa5],
  ]) {
    const codes = [generic, leftCode, rightCode];
    const states = () => page.evaluate((values) => values.map((code) => inputState.keyState(code, false)), codes);
    await page.keyboard.down(left);
    await page.keyboard.down(right);
    assert.deepEqual(await states(), [1, 1, 1]);
    assert.deepEqual(await page.evaluate((values) => values.map((code) => inputState.keyState(code, true)), codes), [1, 1, 1]);
    assert.deepEqual(await page.evaluate((values) => values.map((code) => inputState.keyState(code, true)), codes), [0, 0, 0]);
    await page.keyboard.up(left);
    assert.deepEqual(await states(), [1, 0, 1]);
    await page.keyboard.down(left);
    await page.keyboard.up(right);
    assert.deepEqual(await states(), [1, 1, 0]);
    await page.keyboard.up(left);
    assert.deepEqual(await states(), [0, 0, 0]);
  }

  assert.deepEqual(await page.evaluate(() => {
    const key = (type, location) => window.dispatchEvent(new KeyboardEvent(type, { key: "Shift", location }));
    key("keydown", 1);
    key("keydown", 2);
    key("keyup", 1);
    const remaining = [0x10, 0xa0, 0xa1].map((code) => inputState.keyState(code, false));
    key("keyup", 2);
    return remaining;
  }), [1, 0, 1]);

  await page.keyboard.down("Enter");
  await page.keyboard.down("NumpadEnter");
  await page.keyboard.up("Enter");
  assert.equal(await page.evaluate(() => inputState.keyState(13, false)), 1);
  await page.keyboard.up("NumpadEnter");
  assert.equal(await page.evaluate(() => inputState.keyState(13, false)), 0);

  const uiCounts = await page.evaluate(() => ({
    primitive: primitiveInputs.length,
    hotkey: hotkeyInputs.length,
  }));
  await page.locator("#editor-separator").focus();
  await page.keyboard.press("ArrowLeft");
  await page.locator("#breakpoint-gutter").focus();
  await page.keyboard.press("Enter");
  assert.deepEqual(await page.evaluate(() => customControlKeys), ["ArrowLeft", "Enter"]);
  assert.deepEqual(
    await page.evaluate(() => ({ primitive: primitiveInputs.length, hotkey: hotkeyInputs.length })),
    uiCounts,
  );
  await page.locator("#settings").click();
  await page.locator("#editor-input").focus();
  await page.keyboard.press("A");
  await page.locator("#settings").evaluate((element) =>
    element.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: 20 })),
  );
  assert.deepEqual(
    await page.evaluate(() => ({ primitive: primitiveInputs.length, hotkey: hotkeyInputs.length })),
    uiCounts,
  );

  const button = page.locator("button.console-choice:not(.disabled-choice)");
  const box = await button.boundingBox();
  assert.ok(box);
  await page.mouse.move(box.x + 2, box.y + 2);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "122");
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.mousePosition("x"),
      inputState.mousePosition("y"),
    ]),
    [2, -178],
  );

  const disabledButton = page.locator(".disabled-choice");
  const disabledBox = await disabledButton.boundingBox();
  assert.ok(disabledBox);
  await page.mouse.move(disabledBox.x + 2, disabledBox.y + 2);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "");
  await page.mouse.down();
  await page.mouse.up();
  assert.deepEqual(
    await page.evaluate(() => {
      const input = primitiveInputs.filter((value) => value.eventType === 1).at(-1);
      return [input.mapColor, String(input.buttonValue), input.buttonText];
    }),
    [-1, "0", null],
  );
  await page.evaluate(() => {
    primitiveInputs.length = 0;
  });
  await page.mouse.move(box.x + 2, box.y + 2);

  await page.mouse.down();
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.keyState(1, false),
      inputState.keyState(1, true),
      inputState.keyState(1, true),
    ]),
    [1, 1, 0],
  );
  await button.evaluate((element) =>
    element.dispatchEvent(new PointerEvent("pointercancel", { bubbles: true })),
  );
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.keyState(1, false),
      inputState.keyState(1, true),
    ]),
    [0, 0],
  );
  await page.mouse.up();
  assert.deepEqual(
    await page.evaluate(() => {
      const input = primitiveInputs.find((value) => value.eventType === 1);
      return [
        input.eventType,
        input.value,
        input.x,
        input.y,
        input.mapColor,
        String(input.buttonValue),
        input.buttonText,
      ];
    }),
    [1, 0x100000, 2, -178, -1, "122", null],
  );
  await page.evaluate(() => {
    globalThis.selectedMapColor = -2;
    inputState.setClientBackground({
      buttonAt: (x, y) => (x === 2 && y === 2 ? 0x123456 : -1),
      select: (value) => {
        selectedMapColor = value;
      },
    });
  });
  await page.mouse.move(box.x + 2, box.y + 2);
  assert.equal(await page.evaluate(() => selectedMapColor), 0x123456);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "");
  const settingsBox = await page.locator("#settings").boundingBox();
  assert.ok(settingsBox);
  await page.mouse.move(settingsBox.x + 2, settingsBox.y + 2);
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.mousePosition("x"),
      inputState.mousePosition("y"),
      selectedMapColor,
    ]),
    [2, -178, -1],
  );
  await page.mouse.move(box.x + 2, box.y + 2);
  await page.mouse.down();
  await page.mouse.move(settingsBox.x + 2, settingsBox.y + 2);
  await page.mouse.up();
  assert.deepEqual(
    await page.evaluate(() => [
      inputState.keyState(1, false),
      inputState.mousePosition("x"),
      inputState.mousePosition("y"),
    ]),
    [0, 2, -178],
  );
  assert.deepEqual(
    await page.evaluate(() => {
      const input = primitiveInputs.filter((value) => value.eventType === 1).at(-1);
      return [input.mapColor, String(input.buttonValue), input.buttonText];
    }),
    [0x123456, "0", null],
  );
  const wheel = (deltaX, deltaY) => page.locator("#console").dispatchEvent("wheel", {
    bubbles: true, clientX: 45, clientY: 35, deltaX, deltaY,
  });
  await wheel(20, 0);
  assert.equal(await page.evaluate(() => primitiveInputs.some((value) => value.eventType === 2)), false);
  await wheel(0, 20);
  assert.deepEqual(
    await page.evaluate(() => {
      const input = primitiveInputs.find((value) => value.eventType === 2);
      return [input.value, input.x, input.y];
    }),
    [-120, 2, -178],
  );
  await page.evaluate(() => inputState.dispose());
  await page.setContent('<button id="outside" style="position:absolute;left:400px;top:0">Outside</button><main id="console" style="position:absolute;left:40px;top:30px;width:300px;height:180px"></main>');
  await page.addStyleTag({ path: "runtime/style.css" });
  await page.evaluate(() => {
    const root = document.querySelector("#console");
    const model = new BreraInputTest.ConsoleModel();
    model.apply([{ op: "button", label: "Number", value: { type: "int", value: 7 } }, { op: "newline" }]);
    const renderer = new BreraInputTest.ConsoleRenderer(root, { onInput(value) { window.directSubmissions.push(value); return true; } });
    renderer.render(model.lines);
    window.directSubmissions = [];
    window.observedInputs = [];
    window.inputState = new BreraInputTest.InputState(window, root, (event) => window.observedInputs.push(event));
    window.choiceModel = model;
    window.choiceRenderer = renderer;
  });
  const numberChoice = page.locator(".console-choice").first();
  const runningChoice = await numberChoice.boundingBox();
  assert.equal(await numberChoice.isDisabled(), true);
  await page.mouse.move(runningChoice.x + 2, runningChoice.y + 2);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "7");
  await page.mouse.move(-5, -5);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "");
  await page.mouse.move(420, 5);
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "");
  await page.evaluate(() => {
    document.querySelector("#outside").hidden = true;
    document.querySelector("#console").style.left = "410px";
    document.querySelector("#console").style.top = "0px";
  });
  assert.equal(await page.evaluate(() => inputState.hoveredButton()), "7");
  await page.evaluate(() => {
    document.querySelector("#outside").hidden = false;
    document.querySelector("#console").style.left = "40px";
    document.querySelector("#console").style.top = "30px";
  });
  await page.evaluate(() => {
    choiceModel.activateChoices(10, false);
    choiceRenderer.render(choiceModel.lines, choiceModel.activeChoiceGeneration, false, "primitiveMouseKey");
    inputState.refreshPointer();
  });
  const activeNumber = await numberChoice.boundingBox();
  await page.mouse.move(activeNumber.x + 2, activeNumber.y + 2);
  assert.equal(await numberChoice.isDisabled(), true);
  assert.equal(await numberChoice.evaluate((choice) => choice.classList.contains("choice-pointing")), true);
  const outline = () => numberChoice.evaluate((choice) => getComputedStyle(choice).outlineStyle);
  assert.equal(await outline(), "solid");
  await page.evaluate(() => {
    inputState.setClientBackground({ buttonAt: () => 11, select() {} });
    inputState.refreshPointer();
  });
  assert.equal(await outline(), "none");
  await page.evaluate(() => {
    inputState.setClientBackground(null);
    inputState.refreshPointer();
  });
  await page.mouse.click(activeNumber.x + 2, activeNumber.y + 2);
  assert.deepEqual(await page.evaluate(() => {
    const event = observedInputs.filter((input) => input.eventType === 1).at(-1);
    return [String(event.buttonValue), event.buttonText, directSubmissions];
  }), ["7", null, []]);
  await page.evaluate(() => {
    choiceModel.apply([{ op: "button", label: "String", value: { type: "string", value: "hello" } }, { op: "newline" }]);
    choiceModel.activateChoices(11, false);
    choiceRenderer.render(choiceModel.lines, choiceModel.activeChoiceGeneration, false, "primitiveMouseKey");
  });
  const oldChoice = await numberChoice.boundingBox();
  await page.mouse.click(oldChoice.x + 2, oldChoice.y + 2);
  assert.deepEqual(await page.evaluate(() => {
    const event = observedInputs.filter((input) => input.eventType === 1).at(-1);
    return [String(event.buttonValue), event.buttonText];
  }), ["0", null]);
  const stringChoice = await page.locator(".console-choice").nth(1).boundingBox();
  await page.mouse.click(stringChoice.x + 2, stringChoice.y + 2);
  assert.deepEqual(await page.evaluate(() => {
    const event = observedInputs.filter((input) => input.eventType === 1).at(-1);
    return [String(event.buttonValue), event.buttonText, directSubmissions];
  }), ["0", "hello", []]);
  await page.evaluate(() => inputState.dispose());
  console.log("input state ok");
} finally {
  await browser.close();
}
