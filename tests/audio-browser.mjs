import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({ stdin: {
  contents: 'export {ProjectHost} from "./web/runtime/project.ts";', resolveDir: process.cwd(),
}, bundle: true, write: false, format: "iife", globalName: "AudioTest" });
const browser = await launchChromium({ args: ["--autoplay-policy=no-user-gesture-required", "--mute-audio"] });
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const result = await page.evaluate(async () => {
    const bytes = new Uint8Array(44 + 8000 * 2 * 120);
    const view = new DataView(bytes.buffer);
    const text = (offset, value) => bytes.set(new TextEncoder().encode(value), offset);
    text(0, "RIFF"); view.setUint32(4, bytes.length - 8, true);
    text(8, "WAVEfmt "); view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, 8000, true); view.setUint32(28, 16000, true);
    view.setUint16(32, 2, true); view.setUint16(34, 16, true);
    text(36, "data"); view.setUint32(40, bytes.length - 44, true);
    const nativeAudio = globalThis.Audio;
    const instances = [];
    globalThis.Audio = function(...args) {
      const audio = new nativeAudio(...args);
      instances.push(audio);
      return audio;
    };
    const provider = {
      kind: "http", identity: "audio-browser", writable: false,
      capabilities: { list: true, read: true, write: false, delete: false },
      async list(path) {
        return path === "" ? [{ path: "sound", directory: true }]
          : path === "sound" ? [{ path: "sound/tone.wav", directory: false }] : [];
      },
      async readFile(path) { return path === "sound/tone.wav" ? bytes : null; },
      async writeFile() {}, async deleteFile() {},
    };
    const host = new AudioTest.ProjectHost(provider, () => true);
    let finish;
    const done = new Promise(resolve => { finish = resolve; });
    const runtime = await Brera.createRuntime({
      host: { audio: (...args) => host.audio(...args) },
      onEvent(event) { if (["needInput", "halt", "fault"].includes(event.type)) finish(event); },
    });
    let timer;
    try {
      await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/TEST.ERB", layer: 0,
        text: '@SYSTEM_TITLE\nREPEAT 12\nPLAYSOUND "tone.wav"\nREND\nINPUT\nRETURN\n' }] });
      await runtime.start();
      const event = await Promise.race([done, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("audio fixture timed out")), 30000);
      })]);
      const playing = instances.filter(audio => !audio.paused && !audio.ended).length;
      const reused = [instances[0], instances[10]].every(audio => audio?.paused && !audio.getAttribute("src"));
      host.dispose();
      return { event, created: instances.length, playing, reused, stopped: instances.every(audio => audio.paused) };
    } finally { clearTimeout(timer); await runtime.dispose(); host.dispose(); globalThis.Audio = nativeAudio; }
  });
  assert.equal(result.event.type, "needInput", JSON.stringify(result));
  assert.equal(result.created, 12);
  assert.equal(result.playing, 10);
  assert.equal(result.reused, true);
  assert.equal(result.stopped, true);
  console.log("native browser audio channel limit ok");
} finally { await browser.close(); }
