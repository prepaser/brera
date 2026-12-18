import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { EventEmitter } from "node:events";
import { chmod, lstat, readFile, readlink, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { acquireKernelBuildLock, runKernelBuildCommand, terminateChildTree } from "../../tools/kernel-build-lock.mjs";
import { terminateWindowsTree } from "../../tools/process-tree.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("kernel-build-lock-");
if (process.env.BRERA_TEST_TMPDIR) {
  process.env.BRERA_BUILD_LOCK_GOCACHE ??= join(directory, "go-cache");
  process.env.BRERA_BUILD_LOCK_GOTMPDIR ??= join(directory, "go-tmp");
}
const pidFile = join(directory, "grandchild.pid");
const startedPidFile = join(directory, "started.pid");
const fixture = join(directory, "fixture.mjs");
const acquisitionWrapper = join(directory, "acquisition-wrapper.mjs");
const marker = `brera-lock-child-${randomUUID()}`;
const childSource = `process.on('SIGTERM', () => {}); const fs = require('node:fs'); fs.writeFileSync(${JSON.stringify(`${pidFile}.tmp`)}, String(process.pid)); fs.renameSync(${JSON.stringify(`${pidFile}.tmp`)}, ${JSON.stringify(pidFile)}); /* ${marker} */ setInterval(() => {}, 1000)`;
const spawnFixture = `const child = spawn(process.execPath, ["-e", ${JSON.stringify(childSource)}], { stdio: "ignore" });
  writeFileSync(${JSON.stringify(`${startedPidFile}.tmp`)}, String(child.pid));
  renameSync(${JSON.stringify(`${startedPidFile}.tmp`)}, ${JSON.stringify(startedPidFile)});`;
await writeFile(fixture, `
  import { spawn } from "node:child_process";
  import { renameSync, writeFileSync } from "node:fs";
  ${spawnFixture}
  setInterval(() => {}, 1000);
`);
await writeFile(acquisitionWrapper, `#!/usr/bin/env node
  import { spawn } from "node:child_process";
  import { renameSync, writeFileSync } from "node:fs";
  process.on("SIGTERM", () => process.exit(0));
  ${spawnFixture}
  setInterval(() => {}, 1000);
`);
await chmod(acquisitionWrapper, 0o755);

const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

const stalledTaskkill = new EventEmitter();
stalledTaskkill.kill = () => true;
stalledTaskkill.unref = () => {};
let forced = false;
const startedAt = performance.now();
const stalledChild = new EventEmitter();
stalledChild.pid = 1234;
stalledChild.exitCode = null;
stalledChild.signalCode = null;
stalledChild.kill = () => true;
let detached = false;
stalledChild.unref = () => { detached = true; };
const keepAlive = setInterval(() => {}, 100);
try {
  await assert.rejects(
    terminateChildTree(
      stalledChild,
      "win32",
      (child, force) => {
        if (force) {
          forced = true;
          return Promise.resolve({ ok: false, treeUnknown: true });
        }
        return terminateWindowsTree(child, false, () => stalledTaskkill);
      },
      { killGraceMs: 10, drainGraceMs: 10 },
    ),
    /build process tree did not drain/,
  );
} finally {
  clearInterval(keepAlive);
}
assert.equal(forced, true);
assert.equal(detached, true);
assert.ok(performance.now() - startedAt < 4_000, "stalled taskkill did not stay bounded");

const children = new Set();
const controllers = [];
const pending = [];
const locks = new Set();
const track = (promise) => {
  pending.push(promise);
  promise.catch(() => {});
  return promise;
};
const trackLock = async (promise) => {
  const release = await promise;
  if (!release) return null;
  locks.add(release);
  return async () => {
    try { return await release(); } finally { locks.delete(release); }
  };
};
const remember = (pid) => {
  if (Number.isSafeInteger(pid) && pid > 0) children.add(pid);
  return pid;
};
let grandchild;
try {
  const controller = new AbortController();
  controllers.push(controller);
  const command = track(runKernelBuildCommand(
    join(directory, `.build-lock-${randomUUID()}`),
    process.execPath,
    [fixture],
    { signal: controller.signal },
  ));
  for (let index = 0; index < 3_000; index += 1) {
    try {
      grandchild = remember(Number((await readFile(pidFile, "utf8")).trim()));
      if (Number.isSafeInteger(grandchild) && grandchild > 0) break;
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
  assert.ok(Number.isSafeInteger(grandchild) && grandchild > 0, "fixture did not start its grandchild");
  controller.abort("test");
  assert.equal(await command, 1, "cancelled build did not return a failure code");
  for (let index = 0; index < 200 && alive(grandchild); index += 1) await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(alive(grandchild), false, "build cancellation retained a grandchild process");
  children.delete(grandchild);

  await rm(pidFile, { force: true });
  await rm(startedPidFile, { force: true });
  const helperDeathLock = join(directory, `.helper-death-lock-${randomUUID()}`);
  const helperDeathController = new AbortController();
  controllers.push(helperDeathController);
  const helperDeath = track(runKernelBuildCommand(helperDeathLock, process.execPath, [fixture], { signal: helperDeathController.signal }));
  let helperDeathMetadata;
  let helperDeathGrandchild;
  for (let index = 0; index < 3_000; index += 1) {
    try {
      helperDeathMetadata = JSON.parse(await readFile(helperDeathLock, "utf8"));
      helperDeathGrandchild = remember(Number((await readFile(pidFile, "utf8")).trim()));
      if (Number.isSafeInteger(helperDeathMetadata.commandPid) && helperDeathMetadata.commandPid > 0
        && Number.isSafeInteger(helperDeathGrandchild) && helperDeathGrandchild > 0) break;
    } catch {}
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.ok(Number.isSafeInteger(helperDeathMetadata?.helperPid) && helperDeathMetadata.helperPid > 0, "supervisor metadata did not identify its helper");
  assert.ok(Number.isSafeInteger(helperDeathMetadata?.commandPid) && helperDeathMetadata.commandPid > 0, "supervisor metadata did not identify its command");
  assert.ok(Number.isSafeInteger(helperDeathGrandchild) && helperDeathGrandchild > 0, "supervisor fixture did not start its grandchild");
  process.kill(helperDeathMetadata.helperPid, "SIGKILL");
  assert.equal(await helperDeath, 1, "helper death did not fail the supervised build");
  for (let index = 0; index < 200 && alive(helperDeathGrandchild); index += 1) await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(alive(helperDeathGrandchild), false, "helper death retained the supervised process tree");
  children.delete(helperDeathGrandchild);
  await rm(pidFile, { force: true });
  await rm(startedPidFile, { force: true });
  await assert.rejects(readFile(helperDeathLock), { code: "ENOENT" });

  const ownershipLossLock = join(directory, `.ownership-loss-lock-${randomUUID()}`);
  let reportLoss;
  const lossReported = new Promise((resolve) => { reportLoss = resolve; });
  const ownershipRelease = await trackLock(acquireKernelBuildLock(ownershipLossLock, { onLoss: reportLoss }));
  const ownership = JSON.parse(await readFile(ownershipLossLock, "utf8"));
  assert.ok(Number.isSafeInteger(ownership.helperPid) && ownership.helperPid > 0, "lock metadata did not identify its helper");
  process.kill(ownership.helperPid, "SIGKILL");
  await lossReported;
  assert.equal(await trackLock(acquireKernelBuildLock(ownershipLossLock, { tryOnly: true })), null, "helper loss released the parent-owned lock too early");
  await assert.rejects(ownershipRelease(), /ownership/);
  const recoveredRelease = await trackLock(acquireKernelBuildLock(ownershipLossLock));
  await recoveredRelease();

  const permissionLock = join(directory, `.permission-release-lock-${randomUUID()}`);
  const permissionRelease = await trackLock(acquireKernelBuildLock(permissionLock));
  await chmod(permissionLock, 0o000);
  await assert.rejects(permissionRelease(), /EACCES|permission denied/);
  await chmod(permissionLock, 0o600);
  const permissionRecovery = await trackLock(acquireKernelBuildLock(permissionLock));
  await permissionRecovery();

  const markerSymlinkLock = join(directory, `.marker-symlink-lock-${randomUUID()}`);
  const markerSymlink = `${markerSymlinkLock}.release`;
  const markerTarget = join(directory, "marker-symlink-target");
  await writeFile(markerTarget, "untouched");
  await symlink(markerTarget, markerSymlink);
  const markerSymlinkRelease = await trackLock(acquireKernelBuildLock(markerSymlinkLock));
  await assert.rejects(markerSymlinkRelease(), /manual recovery/);
  assert.equal(await readlink(markerSymlink), markerTarget, "release marker followed a pre-existing symlink");
  assert.equal(await readFile(markerTarget, "utf8"), "untouched", "release marker overwrote an external target");
  await assert.rejects(lstat(markerSymlinkLock), { code: "ENOENT" });

  const changedOwnerLock = join(directory, `.changed-owner-lock-${randomUUID()}`);
  const changedOwnerRelease = await trackLock(acquireKernelBuildLock(changedOwnerLock));
  const changedOwner = JSON.parse(await readFile(changedOwnerLock, "utf8"));
  await writeFile(changedOwnerLock, `${JSON.stringify({ ...changedOwner, token: randomUUID() })}\n`);
  await assert.rejects(changedOwnerRelease(), /ownership changed/);
  await rm(changedOwnerLock, { force: true });

  await rm(pidFile, { force: true });
  const acquisitionController = new AbortController();
  controllers.push(acquisitionController);
  const acquisition = track(trackLock(acquireKernelBuildLock(
    join(directory, `.acquisition-lock-${randomUUID()}`),
    { helper: acquisitionWrapper, signal: acquisitionController.signal },
  )));
  for (let index = 0; index < 3_000; index += 1) {
    try {
      grandchild = remember(Number((await readFile(pidFile, "utf8")).trim()));
      if (Number.isSafeInteger(grandchild) && grandchild > 0) break;
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
  assert.ok(Number.isSafeInteger(grandchild) && grandchild > 0, "acquisition fixture did not start its grandchild");
  acquisitionController.abort("test");
  await assert.rejects(acquisition, /cancelled/);
  for (let index = 0; index < 200 && alive(grandchild); index += 1) await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(alive(grandchild), false, "acquisition cancellation retained a grandchild process");
  children.delete(grandchild);
  await rm(pidFile, { force: true });
  await rm(startedPidFile, { force: true });
} finally {
  for (const controller of controllers) controller.abort("test cleanup");
  for (const path of [pidFile, startedPidFile]) {
    try { remember(Number((await readFile(path, "utf8")).trim())); } catch {}
  }
  for (const pid of children) {
    if (!alive(pid)) continue;
    if (process.platform === "linux") {
      try {
        if (!(await readFile(`/proc/${pid}/cmdline`, "utf8")).includes(marker)) continue;
      } catch { continue; }
    }
    try { process.kill(pid, "SIGKILL"); } catch {}
  }
  let timeout;
  await Promise.race([Promise.allSettled(pending), new Promise((resolve) => { timeout = setTimeout(resolve, 5_000); })]);
  clearTimeout(timeout);
  await Promise.allSettled([...locks].map((release) => release()));
  await rm(directory, { recursive: true, force: true });
}

console.log("kernel build lock cancellation ok");
