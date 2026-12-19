import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { promisify } from "node:util";

import { goTestEnvironment, makeWorkspaceTemp, useWorkspaceTemp } from "../lib/workspace-temp.mjs";

const exec = promisify(execFile);
const root = resolve(import.meta.dirname, "../..");
const directory = await makeWorkspaceTemp("brera-workspace-temp-");
const env = await goTestEnvironment(directory);

try {
  const temporaryRoot = await useWorkspaceTemp();
  assert.equal(temporaryRoot, dirname(directory));
  assert.equal(tmpdir(), temporaryRoot);
  for (const key of ["TMPDIR", "TMP", "TEMP"]) assert.equal(process.env[key], temporaryRoot);
  const { stdout: goCache } = await exec("go", ["env", "GOCACHE"], { env: { ...process.env, GOTOOLCHAIN: "auto" } });
  assert.equal(env.GOCACHE, process.env.BRERA_TEST_GOCACHE ?? goCache.trim());
  const override = join(directory, ".override-cache");
  assert.equal((await goTestEnvironment(directory, { GOCACHE: override })).GOCACHE, override);
  const previousCache = process.env.BRERA_TEST_GOCACHE;
  process.env.BRERA_TEST_GOCACHE = join(directory, ".shared-cache");
  try {
    assert.equal((await goTestEnvironment(directory)).GOCACHE, process.env.BRERA_TEST_GOCACHE);
    assert.equal((await goTestEnvironment(directory, { GOCACHE: override })).GOCACHE, override);
  } finally {
    if (previousCache === undefined) delete process.env.BRERA_TEST_GOCACHE;
    else process.env.BRERA_TEST_GOCACHE = previousCache;
  }
  const rootRelative = relative(root, temporaryRoot);
  assert.ok(
    isAbsolute(rootRelative) || rootRelative === ".." || rootRelative.startsWith(`..${sep}`) || basename(temporaryRoot).startsWith("."),
    "test temporary root is visible to Go package discovery",
  );
  assert.ok(basename(env.GOTMPDIR).startsWith("."), "Go work directory is visible to package discovery");
  await mkdir(join(env.GOTMPDIR, "fixture"));
  await writeFile(join(env.GOTMPDIR, "fixture", "fixture.go"), "package fixture\n");
  const { stdout } = await exec("go", ["list", "./..."], { cwd: root, env });
  assert.doesNotMatch(stdout, /fixture/, "Go discovered its own temporary work directory");
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("workspace temporary paths ok");
