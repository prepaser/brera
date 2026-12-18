import assert from "node:assert/strict";
import { readFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";

import { runCommand } from "../lib/process.mjs";
import { goTestEnvironment, makeWorkspaceTemp } from "../lib/workspace-temp.mjs";

const root = resolve(import.meta.dirname, "../..");
const directory = await makeWorkspaceTemp("brera-html-freshness-");
const output = join(directory, "brera.html");
const env = await goTestEnvironment(directory, { BRERA_SKIP_BUILD: "0" });

try {
  await runCommand("go", ["run", "./cmd/brera-gen", "-src", "runtime", "-out", output, "-minify"], {
    cwd: root,
    env,
  });
  const [generated, tracked] = await Promise.all([
    readFile(output),
    readFile(join(root, "brera.html")),
  ]);
  assert.ok(generated.equals(tracked), "brera.html is stale; run npm run build:min");
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("brera.html freshness ok");
