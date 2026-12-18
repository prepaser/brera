import assert from "node:assert/strict";
import { build } from "esbuild";

const bundle = await build({
  stdin: { contents: 'export {ConsoleModel} from "./web/runtime/console-model.ts"; export {InputCountdown} from "./web/runtime/input-countdown.ts";', resolveDir: process.cwd() },
  bundle: true, write: false, format: "esm", platform: "node",
});
const { ConsoleModel, InputCountdown } = await import(`data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`);
const model = new ConsoleModel();
model.apply([
  { op: "color", rgb: 0xff0000 }, { op: "font", name: "custom" },
  { op: "style", bits: 3 }, { op: "alignment", value: "RIGHT" },
  { op: "singleLine", text: "Remaining 10.0" },
]);
const original = structuredClone(model.lines[0]);
let remaining = 1234;
const timer = new InputCountdown(() => model, () => remaining, () => {});
timer.schedule();
assert.equal(model.lines[0].text, "Remaining 10.0", "scheduling changed the deterministic input boundary");
assert.equal(timer.capture(), "Remaining 1.2");
assert.deepEqual(model.lines[0], {
  ...original, text: "Remaining 1.2", segments: [{ ...original.segments[0], text: "Remaining 1.2" }],
});
assert.match(model.logText(), /Remaining 1\.2/u);
const saved = model.snapshot();
remaining = null;
timer.schedule();
model.apply([{ op: "text", text: "4" }, { op: "newline" }]);
assert.deepEqual(model.lines.map(line => line.text), ["Remaining 1.2", "4"]);
assert.equal(timer.restore("Remaining 9.9"), false, "timer changed unrelated output");
model.restore(saved);
assert.equal(timer.restore("Remaining 0.8"), true);
assert.equal(model.lines[0].segments[0].color, 0xff0000);
assert.equal(model.lines[0].transient, false);
assert.equal(timer.restore("arbitrary output"), false);
model.apply([{ op: "clear", lines: 1 }, { op: "singleLine", text: "expired" }]);
assert.deepEqual(model.lines.map(line => line.text), ["expired"]);
assert.equal(timer.restore("Remaining 9.9"), false);
model.restore(saved);
model.apply([{ op: "clear", lines: 1 }]);
assert.equal(model.lines.length, 0);
timer.dispose();
console.log("input countdown model ok");
