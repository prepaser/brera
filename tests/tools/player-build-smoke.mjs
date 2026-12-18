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
const directory = await makeWorkspaceTemp("brera-player-smoke-");
const fixtureRoot = join(directory, "reclamation");
const html = join(directory, "player", "brera-player.html");
const binary = join(directory, "player", process.platform === "win32" ? "brera-player.exe" : "brera-player");
const launcherMarker = "__BRERA_LAUNCHER__=true";
const buildToken = `player-smoke-${randomUUID()}`;
const orphan = join(directory, ".player-staging-orphan");
const env = await goTestEnvironment(directory, {
  BRERA_SKIP_BUILD: "1",
  BRERA_PLAYER_BUILD_DIR: directory,
  BRERA_PLAYER_OUTPUT_DIR: join(directory, "player"),
  BRERA_DESKTOP_BUILD_TOKEN: buildToken,
  CGO_ENABLED: "0",
  GOCACHE: process.env.BRERA_TEST_GOCACHE ?? join(directory, ".go-cache"),
});

try {
  const workspace = await createSmokeWorkspace(root, directory);
  await mkdir(fixtureRoot);
  await Promise.all([
    mkdir(orphan),
  ]);
  const startTime = await processStartTime(process.pid);
  await writeFile(join(directory, ".smoke-lock"), `${JSON.stringify({ pid: process.pid, startTime, createdAt: Date.now() })}\n`);
  const staleSmoke = join(fixtureRoot, ".player-smoke-stale");
  await mkdir(staleSmoke);
  await writeFile(join(staleSmoke, ".smoke-lock"), `${JSON.stringify({ pid: -1 })}\n`);
  await reclaimSmokeDirectories(fixtureRoot, ".player-smoke-");
  await assert.rejects(lstat(staleSmoke), { code: "ENOENT" }, "stale player smoke directory was not reclaimed");
  const liveSmoke = join(fixtureRoot, ".player-smoke-live");
  await mkdir(liveSmoke);
  await writeFile(join(liveSmoke, ".smoke-lock"), `${JSON.stringify({ pid: process.pid, startTime, createdAt: 0 })}\n`);
  const old = new Date(Date.now() - 7 * 60 * 60 * 1000);
  await utimes(liveSmoke, old, old);
  await reclaimSmokeDirectories(fixtureRoot, ".player-smoke-");
  assert.ok((await lstat(liveSmoke)).isDirectory(), "live player smoke directory was reclaimed by age");
  await rm(liveSmoke, { recursive: true, force: true });
  await writeFile(join(orphan, "partial"), "orphaned build");
  await exec(process.execPath, ["tools/build-player.mjs"], { cwd: workspace, env });
  const builtHTML = await readFile(html, "utf8");
  const builtBinary = await readFile(binary);
  assert.match(builtHTML, new RegExp(launcherMarker));
  assert.match(builtHTML, new RegExp(buildToken));
  assert.match(builtHTML, /__BRERA_SMOKE_UI__/);
  assert.ok(builtBinary.includes(Buffer.from(builtHTML)), "player artifact did not embed staged HTML");
  assert.deepEqual(
    (await readdir(directory)).filter((name) => name.startsWith(".player-staging-")),
    [],
    "player staging directory was not cleaned up",
  );
  await assert.rejects(readdir(orphan), { code: "ENOENT" }, "orphaned player staging directory was not removed");
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("player build smoke ok");
