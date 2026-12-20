import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { lstat, mkdir, readFile, readdir, rm, utimes, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { promisify } from "node:util";

import { goTestEnvironment, makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { createSmokeWorkspace, processStartTime, reclaimSmokeDirectories } from "./smoke-workspace.mjs";

const exec = promisify(execFile);
const root = resolve(import.meta.dirname, "../..");
const appSource = join(root, "cmd", "brera", "main.go");
const source = await readFile(appSource, "utf8");
assert.match(source, /^\/\/go:build brera_app$/m, "cmd/brera/main.go must use the brera_app build tag");

const directory = await makeWorkspaceTemp("brera-app-smoke-");
const fixtureRoot = join(directory, "reclamation");
const html = join(directory, "brera.html");
const binary = join(directory, "app", process.platform === "win32" ? "brera.exe" : "brera");
const buildToken = `app-smoke-${randomUUID()}`;
const env = await goTestEnvironment(directory, {
  BRERA_SKIP_BUILD: "1",
  BRERA_APP_BUILD_DIR: directory,
  BRERA_APP_OUTPUT_DIR: join(directory, "app"),
  BRERA_APP_HTML: html,
  BRERA_DESKTOP_BUILD_TOKEN: buildToken,
  CGO_ENABLED: "0",
  GOWORK: join(directory, "missing.go.work"),
});

try {
  const workspace = await createSmokeWorkspace(root, directory);
  await mkdir(fixtureRoot);
  const startTime = await processStartTime(process.pid);
  await writeFile(join(directory, ".smoke-lock"), `${JSON.stringify({ pid: process.pid, startTime, createdAt: Date.now() })}\n`);
  const staleSmoke = join(fixtureRoot, ".app-smoke-stale");
  await mkdir(staleSmoke);
  await writeFile(join(staleSmoke, ".smoke-lock"), `${JSON.stringify({ pid: -1 })}\n`);
  await reclaimSmokeDirectories(fixtureRoot, ".app-smoke-");
  await assert.rejects(lstat(staleSmoke), { code: "ENOENT" }, "stale app smoke directory was not reclaimed");
  const liveSmoke = join(fixtureRoot, ".app-smoke-live");
  await mkdir(liveSmoke);
  await writeFile(join(liveSmoke, ".smoke-lock"), `${JSON.stringify({ pid: process.pid, startTime, createdAt: 0 })}\n`);
  const old = new Date(Date.now() - 7 * 60 * 60 * 1000);
  await utimes(liveSmoke, old, old);
  await reclaimSmokeDirectories(fixtureRoot, ".app-smoke-");
  assert.ok((await lstat(liveSmoke)).isDirectory(), "live app smoke directory was reclaimed by age");
  await rm(liveSmoke, { recursive: true, force: true });
  await exec(process.execPath, ["tools/build-app.mjs"], { cwd: workspace, env });
  const builtHTML = await readFile(html, "utf8");
  const builtBinary = await readFile(binary);
  assert.doesNotMatch(builtHTML, /__BRERA_LAUNCHER__=true/, "app HTML enables launcher mode");
  assert.match(builtHTML, new RegExp(buildToken));
  assert.match(builtHTML, /__BRERA_SMOKE_UI__/);
  assert.ok(builtBinary.includes(Buffer.from(builtHTML)), "app artifact did not embed staged HTML");
  const previousMask = process.umask(0o002);
  try {
    await exec(process.execPath, ["tools/build-app.mjs"], {
      cwd: workspace,
      env: { ...env, BRERA_APP_BUILD_DIR: "relative-build", BRERA_APP_OUTPUT_DIR: join(directory, "relative-app"), BRERA_APP_HTML: join(directory, "relative.html") },
    });
  } finally {
    process.umask(previousMask);
  }
  assert.ok((await lstat(join(directory, "relative-app", process.platform === "win32" ? "brera.exe" : "brera"))).isFile());
  assert.deepEqual(
    (await readdir(directory)).filter((name) => name.startsWith(".app-staging-")),
    [],
    "app staging directory was not cleaned up",
  );
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("app build smoke ok");
