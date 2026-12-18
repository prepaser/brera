import assert from "node:assert/strict";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { encode } from "@msgpack/msgpack";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { runCaptured } from "../lib/process.mjs";

const project = await makeWorkspaceTemp("brera-project-admission-");
try {
  const files = {
    "emuera.config": "Search subfolders:YES\n",
    "ERB/MAIN.ERB": "@SYSTEM_TITLE\nRETURN\n",
  };
  await mkdir(join(project, "ERB"));
  for (const [path, text] of Object.entries(files)) await writeFile(join(project, path), text);
  const run = (target) => runCaptured(process.execPath, ["tools/check-project-admission.mjs", project, "--target", target]);
  const accept = async (target) => {
    const result = await run(target);
    assert.equal(result.code, 0, result.stderr);
    const report = JSON.parse(result.stdout);
    assert.equal(report.target, target);
    assert.equal(report.sources, 1);
  };
  await accept("browser-loose");
  await rm(join(project, "ERB/MAIN.ERB"));
  const emptyLoose = await run("browser-loose");
  assert.equal(emptyLoose.code, 1);
  assert.match(emptyLoose.stderr, /No ERB or ERH sources found/u);
  await writeFile(join(project, "ERB/MAIN.ERB"), files["ERB/MAIN.ERB"]);
  for (let start = 0; start < 2048; start += 16) {
    await Promise.all(Array.from({ length: 16 }, (_, index) => mkdir(join(project, "ERB", `empty-${start + index}`))));
  }
  const rejected = await run("browser-loose");
  assert.equal(rejected.code, 1);
  assert.match(rejected.stderr, /more than 2048 directories/);
  const encodedFiles = Object.entries(files).map(([path, text]) => ({ path, data: new TextEncoder().encode(text) }));
  await writeFile(join(project, ".brera-project.json"), JSON.stringify({ version: 1, files: Object.keys(files) }));
  await writeFile(join(project, ".brera-project.msgpack"), encode({ version: 1, files: encodedFiles }));
  await accept("http-index");
  await accept("http-pack");
  await writeFile(join(project, ".brera-project.json"), JSON.stringify({ version: 1, files: [...Object.keys(files), "ERB/MISSING.ERB"] }));
  const missing = await run("http-index");
  assert.equal(missing.code, 1);
  assert.match(missing.stderr, /Indexed project file is missing: ERB\/MISSING\.ERB/u);
  await writeFile(join(project, ".brera-project.json"), JSON.stringify({ version: 1, files: ["emuera.config"] }));
  const empty = await run("http-index");
  assert.equal(empty.code, 1);
  assert.match(empty.stderr, /No ERB or ERH sources found/u);
  await writeFile(join(project, ".brera-project.msgpack"), encode({ version: 1, files: encodedFiles.filter(({ path }) => path !== "ERB/MAIN.ERB") }));
  const emptyPack = await run("http-pack");
  assert.equal(emptyPack.code, 1);
  assert.match(emptyPack.stderr, /No ERB or ERH sources found/u);
  await writeFile(join(project, ".brera-project.msgpack"), "bad");
  const malformed = await run("http-pack");
  assert.equal(malformed.code, 1);
  assert.match(malformed.stderr, /invalid \.brera-project\.msgpack/u);
} finally {
  await rm(project, { recursive: true, force: true });
}

console.log("project admission targets ok");
