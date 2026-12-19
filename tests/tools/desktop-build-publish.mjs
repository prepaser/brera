import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { chmod, lstat, mkdir, mkdtemp, readFile, readlink, readdir, rename, rm, stat, symlink, utimes, writeFile } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";

import { desktopGoBuildEnvironment, desktopGoCache, desktopTargets, publishDesktop as publishDesktopImpl, recoverOrphans as recoverOrphansImpl, recoverTransactions as recoverTransactionsImpl, runDesktopCommand, terminateWindowsTree, withBuildLock as withBuildLockImpl } from "../../tools/build-desktop.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { terminateWindowsTree as sharedTerminateWindowsTree } from "../../tools/process-tree.mjs";

await import("./desktop-publication-recovery.mjs");

const root = resolve(import.meta.dirname, "../..");
const buildRoot = join(root, "build");
await mkdir(buildRoot, { recursive: true });
const directory = await mkdtemp(join(buildRoot, ".desktop-publish-"));
const outside = await makeWorkspaceTemp("brera-desktop-publish-outside-");
const publicationLockDir = join(directory, "publication-locks");
const processAlive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

async function writeOwnJournal(path, state) {
  const entries = await Promise.all(state.entries.map(async (entry) => ({
    ...entry,
    publishedDigest: entry.publishing || entry.published
      ? createHash("sha256").update(await readFile(entry.output)).digest("hex")
      : null,
    publishing: entry.publishing === true,
    published: entry.published === true,
  })));
  await writeFile(path, `${JSON.stringify({ version: 1, ...state, entries })}\n`);
}

async function fixture(name) {
  const staging = join(directory, `${name}-staging`);
  const outputDir = join(directory, `${name}-output`);
  const outputHTML = join(directory, `${name}.html`);
  const stagedHTML = join(staging, "brera.html");
  const stagedBinary = join(staging, "brera");
  await Promise.all([mkdir(staging), mkdir(outputDir)]);
  await Promise.all([
    writeFile(stagedHTML, `${name} new html`),
    writeFile(stagedBinary, `${name} new binary`, { mode: 0o755 }),
    writeFile(outputHTML, `${name} old html`),
    writeFile(join(outputDir, "brera"), `${name} old binary`),
    writeFile(join(outputDir, "keep"), `${name} keep`),
  ]);
  return { outputDir, outputHTML, stagedHTML, stagedBinary };
}

const publishDesktop = (options) => {
  const names = options.artifacts.map(({ name }) => name);
  const scope = options.recoverySettings ?? {
    buildDir: options.journalDir ?? directory,
    publicationLockDir,
    lock: "direct",
    binary: names[0] ?? "brera",
    allName: names[0] ?? "brera",
    outputDir: options.outputDir,
    outputHTML: options.outputHTML,
  };
  return publishDesktopImpl({
    ...options,
    recoverySettings: {
      ...scope,
      publicationLockDir: scope.publicationLockDir ?? publicationLockDir,
    },
  });
};
const isolatedSettings = (settings) => ({
  ...settings,
  publicationLockDir: settings.publicationLockDir ?? publicationLockDir,
});
const recoverOrphans = (settings, signal) => recoverOrphansImpl(isolatedSettings(settings), signal);
const recoverTransactions = (settings, signal) => recoverTransactionsImpl(isolatedSettings(settings), signal);
const withBuildLock = (settings, action) => withBuildLockImpl(isolatedSettings(settings), action);

try {
  assert.deepEqual(desktopGoCache("/staging", { GOCACHE: "off" }), { path: "off", create: false });
  assert.deepEqual(desktopGoCache("/staging", {}), { path: "/staging/go-cache", create: true });
  assert.deepEqual(desktopGoBuildEnvironment({ GOWORK: "/ambient/go.work" }, "linux", "amd64"), { GOWORK: "off", GOOS: "linux", GOARCH: "amd64", CGO_ENABLED: "0" });
  assert.deepEqual(desktopTargets, [
    ["linux", "amd64"], ["linux", "arm64"],
    ["windows", "amd64"], ["windows", "arm64"],
    ["darwin", "amd64"], ["darwin", "arm64"],
  ]);
  const terminatedSignals = [];
  assert.equal(terminateWindowsTree, sharedTerminateWindowsTree);
  const fakeChild = {
    pid: 1234,
    kill(signal) {
      terminatedSignals.push(signal);
      return false;
    },
  };
  const fakeTaskkill = {
    once(event, handler) {
      if (event === "exit") queueMicrotask(() => handler(1, null));
      return this;
    },
  };
  const taskkillResult = await terminateWindowsTree(fakeChild, true, (command, args, options) => {
    assert.equal(command, "taskkill");
    assert.deepEqual(args, ["/pid", "1234", "/t", "/f"]);
    assert.deepEqual(options, { stdio: "ignore", windowsHide: true });
    return fakeTaskkill;
  });
  assert.equal(taskkillResult.ok, false, "a failed taskkill must not be treated as successful");
  assert.equal(taskkillResult.treeUnknown, true, "a failed taskkill must leave the process tree unverified");
  assert.match(taskkillResult.error.message, /taskkill failed/);
  assert.deepEqual(terminatedSignals, ["SIGKILL"], "failed taskkill did not attempt the child fallback");
  if (process.platform !== "win32") {
    const delayedAbort = new AbortController();
    const originalKill = process.kill;
    const startedAt = performance.now();
    const exitsAt = Date.now() + 1_250;
    process.kill = (pid, signal) => {
      if (pid < 0) {
        if (signal === 0 && Date.now() >= exitsAt) {
          const error = new Error("no such process");
          error.code = "ESRCH";
          throw error;
        }
        return true;
      }
      return originalKill(pid, signal);
    };
    try {
      const delayed = runDesktopCommand(
        process.execPath,
        ["-e", "setTimeout(() => {}, 1250)"],
        process.env,
        delayedAbort.signal,
        directory,
      );
      setTimeout(() => delayedAbort.abort("delayed-exit"), 10);
      await assert.rejects(delayed, /cancelled/);
      assert.ok(performance.now() - startedAt >= 1_100, "cancellation settled before the child exited");
    } finally {
      process.kill = originalKill;
    }

    const processTreeHelper = join(directory, "process-tree-helper.mjs");
    const processTreePID = join(directory, "process-tree.pid");
    await writeFile(processTreeHelper, `
      import { spawn } from "node:child_process";
      import { writeFileSync } from "node:fs";
      if (process.argv[2] === "grandchild") {
        process.on("SIGTERM", () => {});
        writeFileSync(process.argv[3], String(process.pid));
        setInterval(() => {}, 1000);
      } else {
        spawn(process.execPath, [process.argv[1], "grandchild", process.argv[3]], { stdio: "ignore" });
        setInterval(() => {}, 1000);
      }
    `);
    const treeController = new AbortController();
    const command = runDesktopCommand(
      process.execPath,
      [processTreeHelper, "child", processTreePID],
      process.env,
      treeController.signal,
      directory,
    );
    let grandchild = 0;
    try {
      for (let index = 0; index < 200; index += 1) {
        try {
          grandchild = Number((await readFile(processTreePID, "utf8")).trim());
          break;
        } catch {}
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      assert.ok(grandchild > 0, "process-tree fixture did not start its grandchild");
      treeController.abort("test");
      await assert.rejects(command, /cancelled/);
      for (let index = 0; index < 100 && processAlive(grandchild); index += 1) {
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      assert.equal(processAlive(grandchild), false, "desktop cancellation retained a grandchild process");
    } finally {
      treeController.abort("cleanup");
      if (grandchild && processAlive(grandchild)) {
        try { process.kill(grandchild, "SIGKILL"); } catch {}
      }
    }
  }
  const current = await fixture("current");
  await publishDesktop({
    artifacts: [{ name: "brera", staged: current.stagedBinary }],
    outputDir: current.outputDir,
    stagedHTML: current.stagedHTML,
    outputHTML: current.outputHTML,
  });
  await assert.rejects(lstat(current.stagedBinary), { code: "ENOENT" }, "publication retained the staged binary");
  await assert.rejects(lstat(current.stagedHTML), { code: "ENOENT" }, "publication retained the staged HTML");
  assert.equal(await readFile(join(current.outputDir, "brera"), "utf8"), "current new binary");
  assert.ok((await stat(join(current.outputDir, "brera"))).mode & 0o111, "publication dropped executable permissions");
  assert.equal(await readFile(join(current.outputDir, "keep"), "utf8"), "current keep");
  assert.equal(await readFile(current.outputHTML, "utf8"), "current new html");

  const switched = await fixture("mode-switch");
  const staleTarget = join(switched.outputDir, "brera-linux-arm64");
  await writeFile(staleTarget, "previous all-target generation");
  const switchedSettings = { buildDir: directory, publicationLockDir: directory, lock: "mode-switch", binary: "brera", allName: "brera", outputDir: switched.outputDir, outputHTML: switched.outputHTML };
  await publishDesktop({
    artifacts: [{ name: "brera", staged: switched.stagedBinary }],
    outputDir: switched.outputDir,
    stagedHTML: switched.stagedHTML,
    outputHTML: switched.outputHTML,
    journalDir: directory,
    recoverySettings: switchedSettings,
  });
  await assert.rejects(lstat(staleTarget), { code: "ENOENT" }, "mode switch retained an inactive managed artifact");
  assert.equal(await readFile(join(switched.outputDir, "keep"), "utf8"), "mode-switch keep", "mode switch removed an unrelated output");

  const failedSwitch = await fixture("failed-mode-switch");
  const restoredTarget = join(failedSwitch.outputDir, "brera-linux-arm64");
  await writeFile(restoredTarget, "restore all-target generation");
  let failSwitchedHTML = true;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: failedSwitch.stagedBinary }],
      outputDir: failedSwitch.outputDir,
      stagedHTML: failedSwitch.stagedHTML,
      outputHTML: failedSwitch.outputHTML,
      journalDir: directory,
      recoverySettings: { ...switchedSettings, lock: "failed-mode-switch", outputDir: failedSwitch.outputDir, outputHTML: failedSwitch.outputHTML },
      async renameFile(source, destination) {
        if (destination === failedSwitch.outputHTML && failSwitchedHTML) {
          failSwitchedHTML = false;
          throw new Error("injected switched HTML failure");
        }
        await rename(source, destination);
      },
    }),
    /injected switched HTML failure/,
  );
  assert.equal(await readFile(restoredTarget, "utf8"), "restore all-target generation", "failed mode switch did not restore an inactive artifact");
  assert.equal(await readFile(join(failedSwitch.outputDir, "keep"), "utf8"), "failed-mode-switch keep", "failed mode switch changed an unrelated output");

  const durable = await fixture("durable");
  const syncedFiles = [];
  const syncedDirectories = [];
  await publishDesktop({
    artifacts: [{ name: "brera", staged: durable.stagedBinary }],
    outputDir: durable.outputDir,
    stagedHTML: durable.stagedHTML,
    outputHTML: durable.outputHTML,
    async renameFile(source, destination) {
      if (source === durable.stagedBinary) {
        const error = new Error("cross-device fixture");
        error.code = "EXDEV";
        throw error;
      }
      await rename(source, destination);
    },
    async syncFile(path) { syncedFiles.push(path); },
    async syncDirectory(path) { syncedDirectories.push(path); },
  });
  assert.ok(syncedFiles.includes(durable.stagedBinary), "publication did not sync the staged artifact");
  assert.ok(syncedFiles.some((path) => path.includes(".desktop-direct-transaction-") && path.endsWith(".tmp")), "publication did not sync its journal before rename");
  assert.ok(syncedFiles.some((path) => path.includes("publish") && path.endsWith("brera")), "cross-device publication did not sync its copied artifact");
  assert.ok(syncedDirectories.includes(directory), "publication did not sync the journal directory");
  assert.ok(syncedDirectories.includes(durable.outputDir), "publication did not sync the output directory");

  const invalidStaging = join(directory, "invalid-name-staging");
  const invalidOutput = join(directory, "invalid-name-output");
  const invalidHTML = join(directory, "invalid-name.html");
  const escapedArtifact = join(directory, "escaped-artifact");
  await mkdir(invalidStaging);
  await Promise.all([writeFile(join(invalidStaging, "binary"), "invalid binary"), writeFile(join(invalidStaging, "page.html"), "invalid html")]);
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "../escaped-artifact", staged: join(invalidStaging, "binary") }],
      outputDir: invalidOutput,
      stagedHTML: join(invalidStaging, "page.html"),
      outputHTML: invalidHTML,
      journalDir: directory,
    }),
    /invalid desktop artifact name/,
  );
  await assert.rejects(lstat(invalidOutput), { code: "ENOENT" }, "invalid artifact name created the output directory");
  await assert.rejects(lstat(escapedArtifact), { code: "ENOENT" }, "invalid artifact name escaped the output directory");
  assert.equal(await readFile(join(invalidStaging, "binary"), "utf8"), "invalid binary", "invalid artifact validation moved the staged file");

  await assert.rejects(
    publishDesktop({
      artifacts: [
        { name: "Brera", staged: join(invalidStaging, "binary") },
        { name: "brera", staged: join(invalidStaging, "binary") },
      ],
      outputDir: invalidOutput,
      stagedHTML: join(invalidStaging, "page.html"),
      outputHTML: invalidHTML,
      journalDir: directory,
      recoverySettings: { buildDir: directory, lock: "invalid-name", outputDir: invalidOutput, outputHTML: invalidHTML, pathCaseInsensitive: true },
    }),
    /duplicate desktop artifact name/,
  );
  await assert.rejects(lstat(invalidOutput), { code: "ENOENT" }, "duplicate artifact names created the output directory");

  const symlinked = await fixture("symlinked");
  const victim = join(directory, "symlink-victim");
  await writeFile(victim, "do not overwrite");
  await rm(join(symlinked.outputDir, "brera"));
  await symlink(victim, join(symlinked.outputDir, "brera"));
  const keepInode = (await stat(join(symlinked.outputDir, "keep"))).ino;
  await publishDesktop({
    artifacts: [{ name: "brera", staged: symlinked.stagedBinary }],
    outputDir: symlinked.outputDir,
    stagedHTML: symlinked.stagedHTML,
    outputHTML: symlinked.outputHTML,
  });
  assert.equal(await readFile(victim, "utf8"), "do not overwrite", "publication followed an artifact symlink");
  assert.ok((await lstat(join(symlinked.outputDir, "brera"))).isFile(), "publication retained an artifact symlink");
  assert.equal((await stat(join(symlinked.outputDir, "keep"))).ino, keepInode, "publication copied unrelated output");

  const symlinkRollback = await fixture("symlink-rollback");
  const symlinkRollbackVictim = join(directory, "symlink-rollback-victim");
  await writeFile(symlinkRollbackVictim, "symlink rollback old binary");
  await rm(join(symlinkRollback.outputDir, "brera"));
  await symlink(symlinkRollbackVictim, join(symlinkRollback.outputDir, "brera"));
  let failSymlinkHTML = true;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: symlinkRollback.stagedBinary }],
      outputDir: symlinkRollback.outputDir,
      stagedHTML: symlinkRollback.stagedHTML,
      outputHTML: symlinkRollback.outputHTML,
      async renameFile(source, destination) {
        if (destination === symlinkRollback.outputHTML && failSymlinkHTML) {
          failSymlinkHTML = false;
          throw new Error("injected symlink HTML publication failure");
        }
        await rename(source, destination);
      },
    }),
    /injected symlink HTML publication failure/,
  );
  assert.equal(await readlink(join(symlinkRollback.outputDir, "brera")), symlinkRollbackVictim, "symlink rollback did not restore the output leaf");
  assert.equal(await readFile(symlinkRollbackVictim, "utf8"), "symlink rollback old binary", "symlink rollback touched the external target");
  assert.equal(await readFile(symlinkRollback.outputHTML, "utf8"), "symlink-rollback old html", "symlink rollback did not restore HTML");

  const failed = await fixture("failed");
  let failHTML = true;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: failed.stagedBinary }],
      outputDir: failed.outputDir,
      stagedHTML: failed.stagedHTML,
      outputHTML: failed.outputHTML,
      async renameFile(source, destination) {
        if (destination === failed.outputHTML && failHTML) {
          failHTML = false;
          throw new Error("injected HTML publication failure");
        }
        await rename(source, destination);
      },
    }),
    /injected HTML publication failure/,
  );
  assert.equal(await readFile(join(failed.outputDir, "brera"), "utf8"), "failed old binary");
  assert.equal(await readFile(join(failed.outputDir, "keep"), "utf8"), "failed keep");
  assert.equal(await readFile(failed.outputHTML, "utf8"), "failed old html");

  const externalRollback = await fixture("external-rollback");
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: externalRollback.stagedBinary }],
      outputDir: externalRollback.outputDir,
      stagedHTML: externalRollback.stagedHTML,
      outputHTML: externalRollback.outputHTML,
      async renameFile(source, destination) {
        if (destination === externalRollback.outputHTML) {
          await writeFile(join(externalRollback.outputDir, "brera"), "external generation");
          throw new Error("injected external rollback failure");
        }
        await rename(source, destination);
      },
    }),
    /requires manual recovery/,
  );
  assert.equal(await readFile(join(externalRollback.outputDir, "brera"), "utf8"), "external generation");
  assert.ok((await readdir(externalRollback.outputDir)).some((name) => name.includes("-backup-")), "external rollback discarded its backup");
  assert.ok((await readdir(directory)).some((name) => name.startsWith(".desktop-direct-transaction-")), "external rollback discarded its journal");
  const preservedExternalRecovery = new Set(
    (await readdir(directory)).filter(
      (name) => name.includes("external-rollback") || name.startsWith(".desktop-direct-transaction-"),
    ),
  );

  const absent = join(directory, "absent-output");
  const absentStaging = join(directory, "absent-staging");
  const absentHTML = join(directory, "absent.html");
  await mkdir(absentStaging);
  await Promise.all([writeFile(join(absentStaging, "brera"), "new binary"), writeFile(join(absentStaging, "brera.html"), "new html")]);
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(absentStaging, "brera") }],
      outputDir: absent,
      stagedHTML: join(absentStaging, "brera.html"),
      outputHTML: absentHTML,
      async renameFile(source, destination) {
        if (destination === absentHTML) throw new Error("injected absent HTML failure");
        await rename(source, destination);
      },
    }),
    /injected absent HTML failure/,
  );
  await assert.rejects(lstat(absent), { code: "ENOENT" }, "failed publication left a new output directory");

  const cancelled = await fixture("cancelled");
  const controller = new AbortController();
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: cancelled.stagedBinary }],
      outputDir: cancelled.outputDir,
      stagedHTML: cancelled.stagedHTML,
      outputHTML: cancelled.outputHTML,
      signal: controller.signal,
      async renameFile(source, destination) {
        await rename(source, destination);
        if (destination === join(cancelled.outputDir, "brera")) controller.abort("test");
      },
    }),
    /cancelled/,
  );
  assert.equal(await readFile(join(cancelled.outputDir, "brera"), "utf8"), "cancelled old binary", "cancelled publication retained an artifact");
  assert.equal(await readFile(cancelled.outputHTML, "utf8"), "cancelled old html", "cancelled publication changed HTML");

  const committedCancellation = await fixture("committed-cancellation");
  const committedController = new AbortController();
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: committedCancellation.stagedBinary }],
      outputDir: committedCancellation.outputDir,
      stagedHTML: committedCancellation.stagedHTML,
      outputHTML: committedCancellation.outputHTML,
      signal: committedController.signal,
      onCommitted() { committedController.abort("test"); },
    }),
    /cancelled/,
  );
  assert.equal(await readFile(join(committedCancellation.outputDir, "brera"), "utf8"), "committed-cancellation new binary", "committed cancellation rolled back a durable publication");
  assert.equal(await readFile(committedCancellation.outputHTML, "utf8"), "committed-cancellation new html", "committed cancellation rolled back durable HTML");

  const crashDir = join(directory, "crash-output");
  const crashHTML = join(directory, "crash.html");
  const crashBackup = join(crashDir, ".test-brera-backup-crash");
  const crashPending = join(crashDir, ".test-brera-publish-crash");
  await mkdir(crashDir);
  await Promise.all([mkdir(crashBackup), mkdir(crashPending)]);
  await Promise.all([writeFile(join(crashBackup, "previous"), "old crash binary"), writeFile(join(crashDir, "brera"), "new crash binary"), writeFile(crashHTML, "new crash html")]);
  await writeOwnJournal(join(directory, ".desktop-test-transaction-crash.json"), {
    phase: "publishing", kind: "test",
    outputDir: crashDir,
    createdOutput: false,
    entries: [
      { output: join(crashDir, "brera"), pendingDir: crashPending, backupDir: crashBackup, backup: join(crashBackup, "previous"), publishing: true, published: false },
      { output: crashHTML, pendingDir: null, backupDir: null, backup: null, published: true },
    ],
  });
  const crashSettings = { buildDir: directory, lock: "test", staging: ".test-staging-", binary: "brera", allName: "brera", outputDir: crashDir, outputHTML: crashHTML };
  await recoverTransactions(crashSettings);
  assert.equal(await readFile(join(crashDir, "brera"), "utf8"), "old crash binary", "crash recovery retained a mixed artifact generation");
  await assert.rejects(lstat(crashHTML), { code: "ENOENT" }, "crash recovery retained first-publish HTML");
  await assert.rejects(lstat(crashBackup), { code: "ENOENT" }, "crash backup leaked");

  const resumedOutput = join(directory, "resumed-output");
  const resumedHTML = join(directory, "resumed.html");
  const resumedBackup = join(resumedOutput, ".test-brera-backup-resumed");
  const resumedHTMLBackup = join(directory, ".test-resumed.html-backup-resumed");
  await mkdir(resumedOutput);
  await mkdir(resumedBackup);
  await mkdir(resumedHTMLBackup);
  await Promise.all([
    writeFile(join(resumedOutput, "brera"), "resumed old binary"),
    writeFile(resumedHTML, "resumed new html"),
    writeFile(join(resumedHTMLBackup, "previous"), "resumed old html"),
  ]);
  const resumedJournal = join(directory, ".desktop-test-transaction-resumed.json");
  await writeFile(resumedJournal, `${JSON.stringify({
    version: 1,
    phase: "publishing",
    kind: "test",
    outputDir: resumedOutput,
    createdOutput: false,
    entries: [
      {
        output: join(resumedOutput, "brera"),
        pendingDir: null,
        pending: null,
        backupDir: resumedBackup,
        backup: join(resumedBackup, "previous"),
        hadOutput: true,
        originalDigest: createHash("sha256").update("resumed old binary").digest("hex"),
        publishedDigest: createHash("sha256").update("resumed new binary").digest("hex"),
        publishing: false,
        published: true,
      },
      {
        output: resumedHTML,
        pendingDir: null,
        pending: null,
        backupDir: resumedHTMLBackup,
        backup: join(resumedHTMLBackup, "previous"),
        hadOutput: true,
        originalDigest: createHash("sha256").update("resumed old html").digest("hex"),
        publishedDigest: createHash("sha256").update("resumed new html").digest("hex"),
        publishing: false,
        published: true,
      },
    ],
  })}\n`);
  await recoverTransactions({ ...crashSettings, outputDir: resumedOutput, outputHTML: resumedHTML });
  assert.equal(await readFile(join(resumedOutput, "brera"), "utf8"), "resumed old binary", "rollback did not preserve an already-restored artifact");
  assert.equal(await readFile(resumedHTML, "utf8"), "resumed old html", "rollback did not resume remaining entries");
  await assert.rejects(lstat(resumedJournal), { code: "ENOENT" }, "resumed rollback retained its journal");

  const invalidRestoredOutput = join(directory, "invalid-restored-output");
  const invalidRestoredBackup = join(invalidRestoredOutput, ".test-brera-backup-invalid");
  const invalidRestoredHTML = join(directory, "invalid-restored.html");
  const invalidRestoredJournal = join(directory, ".desktop-test-transaction-invalid-restored.json");
  await mkdir(invalidRestoredOutput);
  await mkdir(invalidRestoredBackup);
  await writeFile(invalidRestoredJournal, `${JSON.stringify({
    version: 1,
    phase: "publishing",
    kind: "test",
    outputDir: invalidRestoredOutput,
    createdOutput: false,
    entries: [{
      output: join(invalidRestoredOutput, "brera"),
      pendingDir: null,
      pending: null,
      backupDir: invalidRestoredBackup,
      backup: join(invalidRestoredBackup, "previous"),
      hadOutput: true,
      originalDigest: "0".repeat(64),
      publishedDigest: "1".repeat(64),
      publishing: false,
      published: true,
    }],
  })}\n`);
  await assert.rejects(
    recoverTransactions({ ...crashSettings, outputDir: invalidRestoredOutput, outputHTML: invalidRestoredHTML }),
    /desktop publication missing required backup requires manual recovery: /,
  );
  await rm(invalidRestoredJournal, { force: true });
  await rm(invalidRestoredOutput, { recursive: true, force: true });

  const backupConflictOutput = join(directory, "backup-conflict-output");
  const backupConflictHTML = join(directory, "backup-conflict.html");
  const backupConflictArtifact = join(backupConflictOutput, "brera");
  const backupConflictDir = join(backupConflictOutput, ".test-brera-backup-conflict");
  const backupConflictPrevious = join(backupConflictDir, "previous");
  const backupConflictJournal = join(directory, ".desktop-test-transaction-backup-conflict.json");
  await mkdir(backupConflictDir, { recursive: true });
  await Promise.all([writeFile(backupConflictPrevious, "backup conflict old"), writeFile(backupConflictArtifact, "external")]);
  await writeOwnJournal(backupConflictJournal, {
    phase: "publishing", kind: "test", outputDir: backupConflictOutput, createdOutput: false,
    entries: [{ output: backupConflictArtifact, pendingDir: null, backupDir: backupConflictDir, backup: backupConflictPrevious }],
  });
  await assert.rejects(
    recoverTransactions({ ...crashSettings, outputDir: backupConflictOutput, outputHTML: backupConflictHTML }),
    /desktop publication conflict requires manual recovery/,
  );
  assert.equal(await readFile(backupConflictArtifact, "utf8"), "external", "backup-only recovery overwrote an external desktop artifact");
  await Promise.all([lstat(backupConflictPrevious), lstat(backupConflictJournal)]);
  await Promise.all([rm(backupConflictJournal), rm(backupConflictOutput, { recursive: true })]);

  const backupRecoveryOutput = join(directory, "backup-recovery-output");
  const backupRecoveryHTML = join(directory, "backup-recovery.html");
  const backupRecoveryArtifact = join(backupRecoveryOutput, "brera");
  const backupRecoveryDir = join(backupRecoveryOutput, ".test-brera-backup-recovery");
  const backupRecoveryPrevious = join(backupRecoveryDir, "previous");
  await mkdir(backupRecoveryDir, { recursive: true });
  await writeFile(backupRecoveryPrevious, "backup recovery old");
  await writeOwnJournal(join(directory, ".desktop-test-transaction-backup-recovery.json"), {
    phase: "publishing", kind: "test", outputDir: backupRecoveryOutput, createdOutput: false,
    entries: [{ output: backupRecoveryArtifact, pendingDir: null, backupDir: backupRecoveryDir, backup: backupRecoveryPrevious }],
  });
  await recoverTransactions({ ...crashSettings, outputDir: backupRecoveryOutput, outputHTML: backupRecoveryHTML });
  assert.equal(await readFile(backupRecoveryArtifact, "utf8"), "backup recovery old", "backup-only recovery did not restore the old desktop artifact");
  await assert.rejects(lstat(backupRecoveryDir), { code: "ENOENT" });

  const retiredCrashOutput = join(directory, "retired-crash-output");
  const retiredCrashHTML = join(directory, "retired-crash.html");
  const retiredCrashArtifact = join(retiredCrashOutput, "brera-linux-arm64");
  const retiredCrashBackup = join(retiredCrashOutput, ".test-brera-linux-arm64-backup-crash");
  await mkdir(retiredCrashBackup, { recursive: true });
  await writeFile(join(retiredCrashBackup, "previous"), "retired crash generation");
  await writeOwnJournal(join(directory, ".desktop-test-transaction-retired-crash.json"), {
    phase: "publishing", kind: "test", outputDir: retiredCrashOutput, createdOutput: false,
    entries: [{ output: retiredCrashArtifact, pendingDir: null, backupDir: retiredCrashBackup, backup: join(retiredCrashBackup, "previous"), retired: true }],
  });
  await recoverTransactions({ ...crashSettings, outputDir: retiredCrashOutput, outputHTML: retiredCrashHTML });
  assert.equal(await readFile(retiredCrashArtifact, "utf8"), "retired crash generation", "crash recovery did not restore a retired managed artifact");
  await assert.rejects(lstat(retiredCrashBackup), { code: "ENOENT" }, "retired artifact backup leaked after recovery");

  const caseOutput = join(directory, "case-output");
  const caseHTML = join(directory, "case.html");
  const caseBackup = join(caseOutput, ".app-brera-backup-case");
  const casePending = join(caseOutput, ".app-brera-publish-case");
  await mkdir(caseBackup, { recursive: true });
  await mkdir(casePending);
  await Promise.all([
    writeFile(join(caseBackup, "previous"), "case old binary"),
    writeFile(join(caseOutput, "brera"), "case partial binary"),
    writeFile(caseHTML, "case partial html"),
  ]);
  const caseJournal = join(directory, ".desktop-app-transaction-case.json");
  await writeOwnJournal(caseJournal, {
    phase: "publishing", kind: "app", outputDir: caseOutput, createdOutput: false,
    entries: [
      { output: join(caseOutput, "brera"), pendingDir: casePending, backupDir: caseBackup, backup: join(caseBackup, "previous"), publishing: true, published: false },
      { output: caseHTML, pendingDir: null, backupDir: null, backup: null, published: true },
    ],
  });
  const caseOutputAlias = join(dirname(caseOutput), basename(caseOutput).toUpperCase());
  const caseHTMLAlias = join(dirname(caseHTML), basename(caseHTML).toUpperCase());
  await recoverTransactions({
    ...crashSettings,
    lock: "app",
    outputDir: caseOutputAlias,
    outputHTML: caseHTMLAlias,
    pathCaseInsensitive: true,
    async pathIdentity(path) {
      const absolute = resolve(path);
      if (absolute.toLowerCase() === caseOutputAlias.toLowerCase()) return caseOutput;
      if (absolute.toLowerCase() === caseHTMLAlias.toLowerCase()) return caseHTML;
      return absolute;
    },
  });
  assert.equal(await readFile(join(caseOutput, "brera"), "utf8"), "case old binary", "case-insensitive journal scope did not recover the old artifact");
  await assert.rejects(lstat(caseHTML), { code: "ENOENT" }, "case-insensitive journal scope retained partial HTML");
  await assert.rejects(lstat(caseJournal), { code: "ENOENT" }, "case-insensitive journal was discarded instead of recovered");

  const missingBackupOutput = join(directory, "missing-old-output");
  const missingBackupHTML = join(directory, "missing-backup.html");
  const missingBackupDir = join(missingBackupOutput, ".test-brera-backup-missing");
  await mkdir(missingBackupOutput);
  await Promise.all([writeFile(join(missingBackupOutput, "brera"), "committed binary"), writeFile(missingBackupHTML, "committed html")]);
  const missingBackupJournal = join(directory, ".desktop-test-transaction-missing-backup.json");
  await writeOwnJournal(missingBackupJournal, {
    phase: "committed", kind: "test", outputDir: missingBackupOutput, createdOutput: false,
    entries: [{ output: join(missingBackupOutput, "brera"), pendingDir: null, backupDir: missingBackupDir, backup: join(missingBackupDir, "previous"), published: true }],
  });
  await recoverTransactions({ ...crashSettings, outputDir: missingBackupOutput, outputHTML: missingBackupHTML });
  assert.equal(await readFile(join(missingBackupOutput, "brera"), "utf8"), "committed binary", "missing backup cleanup changed a committed artifact");
  await assert.rejects(lstat(missingBackupJournal), { code: "ENOENT" }, "missing backup journal blocked future recovery");

  const symlinkOrphanOutput = join(directory, "symlink-orphan-output");
  const symlinkOrphanBackup = join(symlinkOrphanOutput, `.app-brera-backup-${randomUUID()}`);
  const symlinkOrphanPrevious = join(symlinkOrphanBackup, "previous");
  const symlinkOrphanTarget = join(outside, "symlink-orphan-target");
  await mkdir(symlinkOrphanBackup, { recursive: true });
  await writeFile(symlinkOrphanTarget, "external orphan");
  await symlink(symlinkOrphanTarget, symlinkOrphanPrevious);
  await assert.rejects(
    recoverOrphans({
      ...crashSettings,
      lock: "app",
      outputDir: symlinkOrphanOutput,
      outputHTML: join(directory, "symlink-orphan.html"),
    }),
    /requires manual recovery/,
  );
  assert.equal((await lstat(symlinkOrphanPrevious)).isSymbolicLink(), true, "desktop orphan recovery consumed a symlink backup");
  await assert.rejects(lstat(join(symlinkOrphanOutput, "brera")), { code: "ENOENT" }, "desktop orphan recovery installed a symlink backup");
  await lstat(symlinkOrphanBackup);

  const firstCrash = join(directory, "first-crash-output");
  const firstPending = join(firstCrash, ".test-brera-publish-crash");
  await mkdir(firstCrash);
  await Promise.all([mkdir(firstPending), writeFile(join(firstCrash, "brera"), "partial")]);
  await writeOwnJournal(join(directory, ".desktop-test-transaction-first-crash.json"), {
    phase: "publishing", kind: "test", outputDir: firstCrash, createdOutput: true,
    entries: [{ output: join(firstCrash, "brera"), pendingDir: firstPending, backupDir: null, backup: null, published: true }],
  });
  await recoverTransactions({ ...crashSettings, outputDir: firstCrash });
  await assert.rejects(lstat(firstCrash), { code: "ENOENT" }, "first-publish crash left a partial output directory");

  const malformedJournal = join(directory, ".desktop-test-transaction-malformed.json");
  const malformedBackup = join(crashDir, ".test-brera-backup-malformed");
  const malformedPending = join(crashDir, ".test-brera-publish-malformed");
  await Promise.all([mkdir(malformedBackup), mkdir(malformedPending)]);
  await writeFile(join(malformedBackup, "previous"), "malformed old binary");
  await writeFile(malformedJournal, "{");
  await assert.rejects(recoverTransactions(crashSettings), /requires manual recovery/);
  assert.ok((await lstat(malformedJournal)).isFile(), "malformed journal evidence was discarded");
  assert.ok((await lstat(malformedBackup)).isDirectory(), "malformed journal backup was heuristically removed");
  assert.ok((await lstat(malformedPending)).isDirectory(), "malformed journal pending output was heuristically removed");
  await Promise.all([rm(malformedJournal), rm(malformedBackup, { recursive: true }), rm(malformedPending, { recursive: true })]);

  const externalVictim = join(outside, "victim");
  const victimPending = join(outside, ".victim-publish-untrusted");
  const victimBackup = join(outside, ".victim-backup-untrusted");
  await Promise.all([writeFile(externalVictim, "do not touch"), mkdir(victimPending), mkdir(victimBackup)]);
  await writeFile(join(victimBackup, "previous"), "old victim");
  const untrustedJournal = join(directory, ".desktop-test-transaction-untrusted.json");
  await writeFile(untrustedJournal, `${JSON.stringify({
    phase: "publishing", kind: "test", outputDir: outside, createdOutput: false,
    entries: [{ output: externalVictim, pendingDir: victimPending, backupDir: victimBackup, backup: join(victimBackup, "previous"), publishing: true, published: true }],
  })}\n`);
  await assert.rejects(recoverTransactions(crashSettings), /requires manual recovery/);
  assert.equal(await readFile(externalVictim, "utf8"), "do not touch", "untrusted journal deleted an external output");
  assert.equal(await readFile(join(victimBackup, "previous"), "utf8"), "old victim", "untrusted journal replaced an external backup");
  assert.ok((await lstat(victimPending)).isDirectory(), "untrusted journal removed an external temporary directory");
  assert.ok((await lstat(untrustedJournal)).isFile(), "untrusted journal evidence was discarded");
  await rm(untrustedJournal);

  const symlinkBackup = join(crashDir, ".test-brera-backup-symlink");
  await Promise.all([writeFile(join(outside, "previous"), "external previous"), symlink(outside, symlinkBackup)]);
  const symlinkJournal = join(directory, ".desktop-test-transaction-symlink.json");
  await writeFile(symlinkJournal, `${JSON.stringify({
    phase: "publishing", kind: "test", outputDir: crashDir, createdOutput: false,
    entries: [{ output: join(crashDir, "brera"), pendingDir: null, backupDir: symlinkBackup, backup: join(symlinkBackup, "previous"), publishing: true, published: true }],
  })}\n`);
  await assert.rejects(recoverTransactions(crashSettings), /requires manual recovery/);
  assert.equal(await readFile(join(crashDir, "brera"), "utf8"), "old crash binary", "symlinked journal replaced an allowed output");
  assert.equal(await readFile(join(outside, "previous"), "utf8"), "external previous", "symlinked journal moved an external backup");
  assert.ok((await lstat(symlinkJournal)).isFile(), "symlinked journal evidence was discarded");
  await rm(symlinkJournal);

  const linkedOutput = join(directory, "linked-output");
  const linkedPending = join(outside, ".brera-publish-linked");
  const linkedVictim = join(outside, "brera");
  await Promise.all([
    symlink(outside, linkedOutput),
    mkdir(linkedPending),
    writeFile(linkedVictim, "linked victim"),
  ]);
  const linkedJournal = join(directory, ".desktop-test-transaction-linked.json");
  await writeFile(linkedJournal, `${JSON.stringify({
    phase: "publishing", kind: "test", outputDir: linkedOutput, createdOutput: false,
    entries: [{ output: join(linkedOutput, "brera"), pendingDir: linkedPending, backupDir: null, backup: null, publishing: true, published: true }],
  })}\n`);
  await assert.rejects(recoverTransactions({ ...crashSettings, outputDir: linkedOutput }), /requires manual recovery/);
  assert.equal(await readFile(linkedVictim, "utf8"), "linked victim", "symlinked output directory escaped recovery scope");
  assert.ok((await lstat(linkedPending)).isDirectory(), "symlinked output directory removed an external temporary directory");
  assert.ok((await lstat(linkedJournal)).isFile(), "symlinked output journal evidence was discarded");
  await rm(linkedJournal);

  const linkedJournalDir = join(directory, "linked-journal-dir");
  await symlink(outside, linkedJournalDir);
  const unsafePublish = await fixture("unsafe-parent");
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: unsafePublish.stagedBinary }],
      outputDir: unsafePublish.outputDir,
      stagedHTML: unsafePublish.stagedHTML,
      outputHTML: unsafePublish.outputHTML,
      journalDir: linkedJournalDir,
    }),
    /unsafe desktop build directory/,
    "publication accepted a symlinked journal parent",
  );
  assert.equal(await readFile(unsafePublish.stagedBinary, "utf8"), "unsafe-parent new binary", "unsafe publication moved a staged artifact");

  const nestedParent = join(directory, "nested-parent");
  const nestedOutside = join(directory, "nested-outside");
  await Promise.all([mkdir(nestedParent), mkdir(nestedOutside)]);
  await symlink(nestedOutside, join(nestedParent, "through"));
  const nestedPublish = await fixture("nested-symlink");
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: nestedPublish.stagedBinary }],
      outputDir: nestedPublish.outputDir,
      stagedHTML: nestedPublish.stagedHTML,
      outputHTML: nestedPublish.outputHTML,
      journalDir: join(nestedParent, "through", "journal"),
    }),
    /unsafe desktop build directory/,
    "publication accepted an intermediate symlinked journal parent",
  );
  await assert.rejects(lstat(join(nestedOutside, "journal")), { code: "ENOENT" }, "intermediate symlink escaped the journal root");

  const lockBuildDir = join(directory, "lock-build");
  const lockOutput = join(lockBuildDir, "output");
  const lockHTML = join(lockBuildDir, "brera.html");
  const lockSettings = { buildDir: lockBuildDir, publicationLockDir: lockBuildDir, lock: "test", staging: ".test-staging-", binary: "brera", allName: "brera", outputDir: lockOutput, outputHTML: lockHTML };
  const binaryBackup = join(lockOutput, ".test-brera-backup-stale");
  const binaryPending = join(lockOutput, ".test-brera-publish-stale");
  const htmlBackup = join(lockBuildDir, ".test-brera.html-backup-stale");
  await Promise.all([mkdir(binaryBackup, { recursive: true }), mkdir(binaryPending, { recursive: true }), mkdir(htmlBackup, { recursive: true })]);
  await Promise.all([
    writeFile(join(binaryBackup, "previous"), "recovered binary"),
    writeFile(join(binaryPending, "brera"), "discarded binary"),
    writeFile(join(htmlBackup, "previous"), "recovered html"),
  ]);
  const deadRotatedLock = join(lockBuildDir, `.test-build-lock.stale-${randomUUID()}`);
  const liveRotatedLock = join(lockBuildDir, `.test-build-lock.stale-${randomUUID()}`);
  const malformedRotatedLock = join(lockBuildDir, `.test-build-lock.stale-${randomUUID()}`);
  const directoryRotatedLock = join(lockBuildDir, `.test-build-lock.stale-${randomUUID()}`);
  await Promise.all([
    writeFile(deadRotatedLock, `${JSON.stringify({ pid: 999999999, startTime: "dead", nonce: randomUUID(), createdAt: Date.now() })}\n`),
    writeFile(liveRotatedLock, `${JSON.stringify({ pid: process.pid, startTime: null, nonce: randomUUID(), createdAt: Date.now() })}\n`),
    writeFile(malformedRotatedLock, "{}\n"),
    mkdir(directoryRotatedLock),
  ]);
  let releaseFirst;
  let firstEntered;
  const firstEnteredPromise = new Promise((resolve) => { firstEntered = resolve; });
  const first = withBuildLock(lockSettings, async () => {
    assert.equal(await readFile(join(lockOutput, "brera"), "utf8"), "recovered binary", "orphaned binary backup was not restored");
    assert.equal(await readFile(lockHTML, "utf8"), "recovered html", "orphaned HTML backup was not restored");
    await assert.rejects(lstat(binaryPending), { code: "ENOENT" }, "orphaned pending artifact was not removed");
    firstEntered();
    await new Promise((resolve) => { releaseFirst = resolve; });
  });
  await firstEnteredPromise;
  let secondEntered = false;
  const second = withBuildLock(lockSettings, async () => { secondEntered = true; });
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(secondEntered, false, "concurrent desktop builds published together");
  releaseFirst();
  await Promise.all([first, second]);
  assert.equal(secondEntered, true, "waiting desktop build did not run");
  await assert.rejects(lstat(join(lockBuildDir, ".test-build-lock")), { code: "ENOENT" }, "desktop build lock metadata leaked");
  assert.ok((await lstat(join(lockBuildDir, ".test-build-lock.guard"))).isFile(), "desktop build guard disappeared");
  await assert.rejects(lstat(deadRotatedLock), { code: "ENOENT" }, "dead rotated desktop build lock was not reclaimed");
  await Promise.all([lstat(liveRotatedLock), lstat(malformedRotatedLock), lstat(directoryRotatedLock)]);
  const leakedPublicationPaths = (await readdir(directory)).filter(
    (name) =>
      (name.includes("-publish-") || name.includes("-backup-")) &&
      !name.endsWith(".guard") &&
      !preservedExternalRecovery.has(name),
  );
  assert.deepEqual(leakedPublicationPaths, [], "publication temporary paths leaked");

  const appLockSettings = { ...lockSettings, lock: "app", outputDir: join(lockBuildDir, "app-output"), outputHTML: join(lockBuildDir, "app.html") };
  const playerLockSettings = { ...lockSettings, lock: "player", outputDir: join(lockBuildDir, "player-output"), outputHTML: join(lockBuildDir, "player.html") };
  let releaseApp;
  let appEntered;
  const appEnteredPromise = new Promise((resolve) => { appEntered = resolve; });
  const appLock = withBuildLock(appLockSettings, async () => {
    appEntered();
    await new Promise((resolve) => { releaseApp = resolve; });
  });
  await appEnteredPromise;
  let playerEntered = false;
  await withBuildLock(playerLockSettings, async () => { playerEntered = true; });
  assert.equal(playerEntered, true, "app lock blocked the independent player build");
  releaseApp();
  await appLock;

  const playerJournalOutput = join(lockBuildDir, "player-journal-output");
  const playerJournalPending = join(playerJournalOutput, ".player-brera-player-publish-active");
  await mkdir(playerJournalPending, { recursive: true });
  await writeFile(join(playerJournalOutput, "brera-player"), "partial player");
  const playerJournal = join(lockBuildDir, ".desktop-player-transaction-active.json");
  await writeOwnJournal(playerJournal, {
    phase: "publishing", kind: "player", outputDir: playerJournalOutput, createdOutput: false,
    entries: [{ output: join(playerJournalOutput, "brera-player"), pendingDir: playerJournalPending, backupDir: null, backup: null, published: true }],
  });
  await recoverTransactions({ ...playerLockSettings, outputDir: playerJournalOutput, outputHTML: join(lockBuildDir, "player-journal.html"), binary: "brera-player", allName: "brera-player" });
  await assert.rejects(lstat(playerJournal), { code: "ENOENT" }, "player recovery did not own its journal");

  const isolatedPlayerJournal = join(lockBuildDir, ".desktop-player-transaction-isolated.json");
  await writeFile(isolatedPlayerJournal, "{}\n");
  await recoverTransactions(appLockSettings);
  assert.ok((await lstat(isolatedPlayerJournal)).isFile(), "app recovery removed a player journal");
  await rm(isolatedPlayerJournal);

  const sharedOutput = join(lockBuildDir, "shared-output");
  const playerPending = join(sharedOutput, ".player-brera-player-publish-active");
  await mkdir(playerPending, { recursive: true });
  await writeFile(join(playerPending, "brera-player"), "active player artifact");
  const sharedApp = { ...lockSettings, lock: "app", outputDir: sharedOutput, outputHTML: join(lockBuildDir, "shared-app.html") };
  await recoverOrphans(sharedApp);
  assert.ok((await lstat(playerPending)).isDirectory(), "app recovery removed a player publication in a shared output directory");

  const sharedHTML = join(lockBuildDir, "shared.html");
  const sharedAppStaging = join(lockBuildDir, "shared-app-staging");
  const sharedPlayerStaging = join(lockBuildDir, "shared-player-staging");
  await Promise.all([mkdir(sharedAppStaging), mkdir(sharedPlayerStaging), writeFile(sharedHTML, "old shared html")]);
  await Promise.all([
    writeFile(join(sharedAppStaging, "brera"), "app binary"),
    writeFile(join(sharedAppStaging, "shared.html"), "app shared html"),
    writeFile(join(sharedPlayerStaging, "brera-player"), "player binary"),
    writeFile(join(sharedPlayerStaging, "shared.html"), "player shared html"),
  ]);
  const sharedAppScope = { ...lockSettings, lock: "app", outputDir: join(lockBuildDir, "shared-app-output"), outputHTML: sharedHTML };
  const sharedPlayerScope = { ...lockSettings, lock: "player", binary: "brera-player", allName: "brera-player", outputDir: join(lockBuildDir, "shared-player-output"), outputHTML: sharedHTML };
  let releaseSharedApp;
  let sharedAppCommitted;
  const sharedAppCommittedPromise = new Promise((resolve) => { sharedAppCommitted = resolve; });
  const sharedAppPublish = publishDesktop({
    artifacts: [{ name: "brera", staged: join(sharedAppStaging, "brera") }],
    outputDir: sharedAppScope.outputDir,
    stagedHTML: join(sharedAppStaging, "shared.html"),
    outputHTML: sharedHTML,
    journalDir: lockBuildDir,
    recoverySettings: sharedAppScope,
    async onCommitted() {
      sharedAppCommitted();
      await new Promise((resolve) => { releaseSharedApp = resolve; });
    },
  });
  await sharedAppCommittedPromise;
  let playerRenameStarted = false;
  const sharedPlayerPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(sharedPlayerStaging, "brera-player") }],
    outputDir: sharedPlayerScope.outputDir,
    stagedHTML: join(sharedPlayerStaging, "shared.html"),
    outputHTML: sharedHTML,
    journalDir: lockBuildDir,
    recoverySettings: sharedPlayerScope,
    async renameFile(source, destination) {
      playerRenameStarted = true;
      await rename(source, destination);
    },
  });
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(playerRenameStarted, false, "independent app/player builds published a shared HTML path concurrently");
  releaseSharedApp();
  await Promise.all([sharedAppPublish, sharedPlayerPublish]);
  assert.equal(await readFile(sharedHTML, "utf8"), "player shared html", "serialized player publication did not complete");

  const recoveryLockOutput = join(lockBuildDir, "recovery-lock-output");
  const recoveryLockHTML = join(lockBuildDir, "recovery-lock.html");
  const recoveryLockBackup = join(recoveryLockOutput, ".app-brera-backup-recovery");
  const recoveryLockPending = join(recoveryLockOutput, ".app-brera-publish-recovery");
  await mkdir(recoveryLockBackup, { recursive: true });
  await mkdir(recoveryLockPending);
  await Promise.all([
    writeFile(join(recoveryLockBackup, "previous"), "recovery old app binary"),
    writeFile(join(recoveryLockOutput, "brera"), "recovery partial app binary"),
    writeFile(recoveryLockHTML, "recovery partial app html"),
  ]);
  const recoveryAppScope = { ...lockSettings, lock: "app", outputDir: recoveryLockOutput, outputHTML: recoveryLockHTML };
  const recoveryPlayerScope = { ...lockSettings, lock: "player", binary: "brera-player", allName: "brera-player", outputDir: recoveryLockOutput, outputHTML: recoveryLockHTML };
  const recoveryJournal = join(lockBuildDir, ".desktop-app-transaction-recovery.json");
  await writeOwnJournal(recoveryJournal, {
    phase: "publishing", kind: "app", outputDir: recoveryLockOutput, createdOutput: false,
    entries: [
      { output: join(recoveryLockOutput, "brera"), pendingDir: recoveryLockPending, backupDir: recoveryLockBackup, backup: join(recoveryLockBackup, "previous"), publishing: true, published: false },
      { output: recoveryLockHTML, pendingDir: null, backupDir: null, backup: null, published: true },
    ],
  });
  const recoveryPlayerStaging = join(lockBuildDir, "recovery-player-staging");
  await mkdir(recoveryPlayerStaging);
  await Promise.all([
    writeFile(join(recoveryPlayerStaging, "brera-player"), "recovery player binary"),
    writeFile(join(recoveryPlayerStaging, "recovery-lock.html"), "recovery player html"),
  ]);
  let releaseRecoveryPlayer;
  let recoveryPlayerCommitted;
  const recoveryPlayerCommittedPromise = new Promise((resolve) => { recoveryPlayerCommitted = resolve; });
  const recoveryPlayerPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(recoveryPlayerStaging, "brera-player") }],
    outputDir: recoveryLockOutput,
    stagedHTML: join(recoveryPlayerStaging, "recovery-lock.html"),
    outputHTML: recoveryLockHTML,
    journalDir: lockBuildDir,
    recoverySettings: recoveryPlayerScope,
    async onCommitted() {
      recoveryPlayerCommitted();
      await new Promise((resolve) => { releaseRecoveryPlayer = resolve; });
    },
  });
  await recoveryPlayerCommittedPromise;
  let recoveryFinished = false;
  let recoveryFailure;
  const recoveryWaiter = recoverTransactions(recoveryAppScope)
    .catch((error) => { recoveryFailure = error; })
    .finally(() => { recoveryFinished = true; });
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(recoveryFinished, false, "recovery changed a path while another kind held its publication lock");
  assert.equal(await readFile(join(recoveryLockOutput, "brera"), "utf8"), "recovery partial app binary", "blocked recovery mutated an artifact");
  releaseRecoveryPlayer();
  await Promise.all([recoveryPlayerPublish, recoveryWaiter]);
  assert.match(recoveryFailure?.message ?? "", /requires manual recovery/, "serialized recovery accepted another committed generation");
  assert.equal(await readFile(join(recoveryLockOutput, "brera"), "utf8"), "recovery partial app binary", "conflicted recovery mutated an artifact");
  assert.equal(await readFile(recoveryLockHTML, "utf8"), "recovery player html", "conflicted recovery replaced the committed player generation");
  assert.ok((await lstat(recoveryJournal)).isFile(), "conflicted recovery discarded its journal");

  const sharedArtifactOutput = join(lockBuildDir, "shared-artifact-output");
  const artifactAppHTML = join(lockBuildDir, "artifact-app.html");
  const artifactPlayerHTML = join(lockBuildDir, "artifact-player.html");
  const artifactAppStaging = join(lockBuildDir, "artifact-app-staging");
  const artifactPlayerStaging = join(lockBuildDir, "artifact-player-staging");
  await Promise.all([mkdir(artifactAppStaging), mkdir(artifactPlayerStaging)]);
  await Promise.all([
    writeFile(join(artifactAppStaging, "brera"), "artifact app binary"),
    writeFile(join(artifactAppStaging, "artifact-app.html"), "artifact app html"),
    writeFile(join(artifactPlayerStaging, "brera-player"), "artifact player binary"),
    writeFile(join(artifactPlayerStaging, "artifact-player.html"), "artifact player html"),
  ]);
  const artifactAppScope = { ...lockSettings, lock: "app", outputDir: sharedArtifactOutput, outputHTML: artifactAppHTML };
  const artifactPlayerScope = { ...lockSettings, lock: "player", binary: "brera-player", allName: "brera-player", outputDir: sharedArtifactOutput, outputHTML: artifactPlayerHTML };
  let releaseArtifactApp;
  let artifactAppCommitted;
  const artifactAppCommittedPromise = new Promise((resolve) => { artifactAppCommitted = resolve; });
  const artifactAppPublish = publishDesktop({
    artifacts: [{ name: "brera", staged: join(artifactAppStaging, "brera") }],
    outputDir: sharedArtifactOutput,
    stagedHTML: join(artifactAppStaging, "artifact-app.html"),
    outputHTML: artifactAppHTML,
    journalDir: lockBuildDir,
    recoverySettings: artifactAppScope,
    async onCommitted() {
      artifactAppCommitted();
      await new Promise((resolve) => { releaseArtifactApp = resolve; });
    },
  });
  await artifactAppCommittedPromise;
  let artifactPlayerRenameStarted = false;
  const artifactPlayerPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(artifactPlayerStaging, "brera-player") }],
    outputDir: sharedArtifactOutput,
    stagedHTML: join(artifactPlayerStaging, "artifact-player.html"),
    outputHTML: artifactPlayerHTML,
    journalDir: lockBuildDir,
    recoverySettings: artifactPlayerScope,
    async renameFile(source, destination) {
      artifactPlayerRenameStarted = true;
      await rename(source, destination);
    },
  });
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(artifactPlayerRenameStarted, false, "independent HTML publications changed a shared output directory concurrently");
  releaseArtifactApp();
  await Promise.all([artifactAppPublish, artifactPlayerPublish]);
  assert.equal(await readFile(join(sharedArtifactOutput, "brera"), "utf8"), "artifact app binary");
  assert.equal(await readFile(join(sharedArtifactOutput, "brera-player"), "utf8"), "artifact player binary");

  const parallelAppStaging = join(lockBuildDir, "parallel-app-staging");
  const parallelPlayerStaging = join(lockBuildDir, "parallel-player-staging");
  await Promise.all([mkdir(parallelAppStaging), mkdir(parallelPlayerStaging)]);
  await Promise.all([
    writeFile(join(parallelAppStaging, "brera"), "parallel app binary"),
    writeFile(join(parallelAppStaging, "parallel-app.html"), "parallel app html"),
    writeFile(join(parallelPlayerStaging, "brera-player"), "parallel player binary"),
    writeFile(join(parallelPlayerStaging, "parallel-player.html"), "parallel player html"),
  ]);
  const parallelAppScope = { ...lockSettings, lock: "app", outputDir: join(lockBuildDir, "parallel-app-output"), outputHTML: join(lockBuildDir, "parallel-app.html") };
  const parallelPlayerScope = { ...lockSettings, lock: "player", binary: "brera-player", allName: "brera-player", outputDir: join(lockBuildDir, "parallel-player-output"), outputHTML: join(lockBuildDir, "parallel-player.html") };
  let releaseParallelApp;
  let parallelAppCommitted;
  const parallelAppCommittedPromise = new Promise((resolve) => { parallelAppCommitted = resolve; });
  const parallelAppPublish = publishDesktop({
    artifacts: [{ name: "brera", staged: join(parallelAppStaging, "brera") }],
    outputDir: parallelAppScope.outputDir,
    stagedHTML: join(parallelAppStaging, "parallel-app.html"),
    outputHTML: parallelAppScope.outputHTML,
    journalDir: lockBuildDir,
    recoverySettings: parallelAppScope,
    async onCommitted() {
      parallelAppCommitted();
      await new Promise((resolve) => { releaseParallelApp = resolve; });
    },
  });
  await parallelAppCommittedPromise;
  assert.ok((await lstat(join(lockBuildDir, ".desktop-publication-build-lock"))).isFile(), "shared publication lock was not held by the first publisher");
  let parallelPlayerRenameStarted = false;
  let markParallelPlayerRename;
  const parallelPlayerRenamePromise = new Promise((resolve) => {
    markParallelPlayerRename = resolve;
  });
  const parallelPlayerPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(parallelPlayerStaging, "brera-player") }],
    outputDir: parallelPlayerScope.outputDir,
    stagedHTML: join(parallelPlayerStaging, "parallel-player.html"),
    outputHTML: parallelPlayerScope.outputHTML,
    journalDir: lockBuildDir,
    recoverySettings: parallelPlayerScope,
    async renameFile(source, destination) {
      parallelPlayerRenameStarted = true;
      markParallelPlayerRename();
      await rename(source, destination);
    },
  });
  const parallelProgressed = await Promise.race([
    parallelPlayerRenamePromise.then(() => true),
    new Promise((resolve) => setTimeout(() => resolve(false), 150)),
  ]);
  releaseParallelApp();
  await Promise.all([parallelAppPublish, parallelPlayerPublish]);
  assert.equal(parallelProgressed, false, "desktop publications escaped the shared transaction lock");

  const localeStaging = join(lockBuildDir, "locale-staging");
  const localeOutput = join(lockBuildDir, "locale-z-output");
  const localeHTML = join(lockBuildDir, "locale-ä.html");
  await mkdir(localeStaging);
  await Promise.all([writeFile(join(localeStaging, "brera"), "locale binary"), writeFile(join(localeStaging, "locale-ä.html"), "locale html")]);
  const originalLocaleCompare = String.prototype.localeCompare;
  String.prototype.localeCompare = () => { throw new Error("publication lock ordering used localeCompare"); };
  try {
    await publishDesktop({
      artifacts: [{ name: "brera", staged: join(localeStaging, "brera") }],
      outputDir: localeOutput,
      stagedHTML: join(localeStaging, "locale-ä.html"),
      outputHTML: localeHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "locale", outputDir: localeOutput, outputHTML: localeHTML },
    });
  } finally {
    String.prototype.localeCompare = originalLocaleCompare;
  }

  const aliasAppStaging = join(lockBuildDir, "alias-app-staging");
  const aliasPlayerStaging = join(lockBuildDir, "alias-player-staging");
  await Promise.all([mkdir(aliasAppStaging), mkdir(aliasPlayerStaging)]);
  await Promise.all([
    writeFile(join(aliasAppStaging, "brera"), "alias app binary"),
    writeFile(join(aliasAppStaging, "alias-B.html"), "alias app html"),
    writeFile(join(aliasPlayerStaging, "brera-player"), "alias player binary"),
    writeFile(join(aliasPlayerStaging, "alias-b.HTML"), "alias player html"),
  ]);
  const aliasAppScope = {
    ...lockSettings,
    lock: "app",
    outputDir: join(lockBuildDir, "alias-a-output"),
    outputHTML: join(lockBuildDir, "alias-B.html"),
    pathCaseInsensitive: true,
  };
  const aliasPlayerScope = {
    ...lockSettings,
    lock: "player",
    binary: "brera-player",
    allName: "brera-player",
    outputDir: join(lockBuildDir, "alias-A-OUTPUT"),
    outputHTML: join(lockBuildDir, "alias-b.HTML"),
    pathCaseInsensitive: true,
  };
  let releaseAliasApp;
  let aliasAppCommitted;
  const aliasAppCommittedPromise = new Promise((resolve) => { aliasAppCommitted = resolve; });
  const aliasAppPublish = publishDesktop({
    artifacts: [{ name: "brera", staged: join(aliasAppStaging, "brera") }],
    outputDir: aliasAppScope.outputDir,
    stagedHTML: join(aliasAppStaging, "alias-B.html"),
    outputHTML: aliasAppScope.outputHTML,
    journalDir: lockBuildDir,
    recoverySettings: aliasAppScope,
    async onCommitted() {
      aliasAppCommitted();
      await new Promise((resolve) => { releaseAliasApp = resolve; });
    },
  });
  await aliasAppCommittedPromise;
  let aliasPlayerRenameStarted = false;
  const aliasPlayerPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(aliasPlayerStaging, "brera-player") }],
    outputDir: aliasPlayerScope.outputDir,
    stagedHTML: join(aliasPlayerStaging, "alias-b.HTML"),
    outputHTML: aliasPlayerScope.outputHTML,
    journalDir: lockBuildDir,
    recoverySettings: aliasPlayerScope,
    async renameFile(source, destination) {
      aliasPlayerRenameStarted = true;
      await rename(source, destination);
    },
  });
  await new Promise((resolve) => setTimeout(resolve, 150));
  assert.equal(aliasPlayerRenameStarted, false, "case-insensitive aliases acquired distinct publication locks");
  releaseAliasApp();
  await Promise.all([aliasAppPublish, aliasPlayerPublish]);

  const releaseFailureStaging = join(lockBuildDir, "release-failure-staging");
  const releaseFailureOutput = join(lockBuildDir, "release-failure-output");
  const releaseFailureHTML = join(lockBuildDir, "release-failure.html");
  await mkdir(releaseFailureStaging);
  await Promise.all([writeFile(join(releaseFailureStaging, "brera"), "release failure binary"), writeFile(join(releaseFailureStaging, "release-failure.html"), "release failure html")]);
  let damagedInnerLock;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(releaseFailureStaging, "brera") }],
      outputDir: releaseFailureOutput,
      stagedHTML: join(releaseFailureStaging, "release-failure.html"),
      outputHTML: releaseFailureHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "release-failure", outputDir: releaseFailureOutput, outputHTML: releaseFailureHTML },
      async onCommitted() {
        const names = await readdir(lockBuildDir);
        damagedInnerLock = join(lockBuildDir, names.find((name) => /^\.desktop-publish-.*-build-lock$/.test(name)));
        await rm(damagedInnerLock);
        await mkdir(damagedInnerLock);
      },
    }),
    (error) => error instanceof AggregateError && error.errors.some((inner) => inner?.code === "EISDIR"),
    "inner release failure was not reported as aggregated cleanup failure",
  );
  await assert.rejects(lstat(join(lockBuildDir, ".desktop-publication-build-lock")), { code: "ENOENT" }, "inner release failure leaked the shared publication lock");
  await rm(damagedInnerLock, { recursive: true, force: true });
  const releaseRecoveryStaging = join(lockBuildDir, "release-recovery-staging");
  const releaseRecoveryOutput = join(lockBuildDir, "release-recovery-output");
  const releaseRecoveryHTML = join(lockBuildDir, "release-recovery.html");
  await mkdir(releaseRecoveryStaging);
  await Promise.all([writeFile(join(releaseRecoveryStaging, "brera"), "release recovery binary"), writeFile(join(releaseRecoveryStaging, "release-recovery.html"), "release recovery html")]);
  await publishDesktop({
    artifacts: [{ name: "brera", staged: join(releaseRecoveryStaging, "brera") }],
    outputDir: releaseRecoveryOutput,
    stagedHTML: join(releaseRecoveryStaging, "release-recovery.html"),
    outputHTML: releaseRecoveryHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "release-recovery", outputDir: releaseRecoveryOutput, outputHTML: releaseRecoveryHTML },
  });
  assert.equal(await readFile(releaseRecoveryHTML, "utf8"), "release recovery html", "next publication was blocked after release cleanup failure");

  const actionFailureStaging = join(lockBuildDir, "action-failure-staging");
  const actionFailureOutput = join(lockBuildDir, "action-failure-output");
  const actionFailureHTML = join(lockBuildDir, "action-failure.html");
  await mkdir(actionFailureStaging);
  await Promise.all([writeFile(join(actionFailureStaging, "brera"), "action failure binary"), writeFile(join(actionFailureStaging, "action-failure.html"), "action failure html")]);
  let damagedActionLock;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(actionFailureStaging, "brera") }],
      outputDir: actionFailureOutput,
      stagedHTML: join(actionFailureStaging, "action-failure.html"),
      outputHTML: actionFailureHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "action-failure", outputDir: actionFailureOutput, outputHTML: actionFailureHTML },
      async renameFile() {
        const names = await readdir(lockBuildDir);
        damagedActionLock = join(lockBuildDir, names.find((name) => /^\.desktop-publish-.*-build-lock$/.test(name)));
        await rm(damagedActionLock);
        await mkdir(damagedActionLock);
        throw new Error("injected publication action failure");
      },
    }),
    (error) => error instanceof AggregateError
      && error.cause?.message === "injected publication action failure"
      && error.errors[0]?.message === "injected publication action failure"
      && error.errors.some((inner) => inner?.code === "EISDIR"),
    "publication action error was not preserved with release cleanup errors",
  );
  await assert.rejects(lstat(join(lockBuildDir, ".desktop-publication-build-lock")), { code: "ENOENT" }, "action failure cleanup leaked the shared publication lock");
  await rm(damagedActionLock, { recursive: true, force: true });

  const undefinedFailureStaging = join(lockBuildDir, "undefined-failure-staging");
  const undefinedFailureOutput = join(lockBuildDir, "undefined-failure-output");
  const undefinedFailureHTML = join(lockBuildDir, "undefined-failure.html");
  await mkdir(undefinedFailureStaging);
  await Promise.all([writeFile(join(undefinedFailureStaging, "brera"), "undefined failure binary"), writeFile(join(undefinedFailureStaging, "undefined-failure.html"), "undefined failure html")]);
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(undefinedFailureStaging, "brera") }],
      outputDir: undefinedFailureOutput,
      stagedHTML: join(undefinedFailureStaging, "undefined-failure.html"),
      outputHTML: undefinedFailureHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "undefined-failure", outputDir: undefinedFailureOutput, outputHTML: undefinedFailureHTML },
      async renameFile() { throw undefined; },
    }),
    (error) => error === undefined,
    "falsy publication failure was treated as success",
  );
  await assert.rejects(lstat(undefinedFailureOutput), { code: "ENOENT" }, "falsy publication failure retained a partial output directory");

  const orphanLockStaging = join(lockBuildDir, "orphan-lock-staging");
  const orphanLockOutput = join(lockBuildDir, "orphan-lock-output");
  const orphanLockHTML = join(lockBuildDir, "orphan-lock.html");
  await mkdir(orphanLockStaging);
  await Promise.all([writeFile(join(orphanLockStaging, "brera"), "orphan lock binary"), writeFile(join(orphanLockStaging, "orphan-lock.html"), "orphan lock html")]);
  let orphanInnerLock;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(orphanLockStaging, "brera") }],
      outputDir: orphanLockOutput,
      stagedHTML: join(orphanLockStaging, "orphan-lock.html"),
      outputHTML: orphanLockHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "orphan-lock", outputDir: orphanLockOutput, outputHTML: orphanLockHTML },
      async onCommitted() {
        const names = await readdir(lockBuildDir);
        orphanInnerLock = join(lockBuildDir, names.find((name) => /^\.desktop-publish-.*-build-lock$/.test(name)));
        await chmod(orphanInnerLock, 0o000);
      },
    }),
    (error) => error instanceof AggregateError && error.errors.some((inner) => inner?.code === "EACCES"),
    "valid orphaned lock release failure was not reported",
  );
  await chmod(orphanInnerLock, 0o600);
  await new Promise((resolve) => setTimeout(resolve, 1_100));
  const orphanRecoveryStaging = join(lockBuildDir, "orphan-recovery-staging");
  await mkdir(orphanRecoveryStaging);
  await Promise.all([writeFile(join(orphanRecoveryStaging, "brera"), "orphan recovery binary"), writeFile(join(orphanRecoveryStaging, "orphan-lock.html"), "orphan recovery html")]);
  await publishDesktop({
    artifacts: [{ name: "brera", staged: join(orphanRecoveryStaging, "brera") }],
    outputDir: orphanLockOutput,
    stagedHTML: join(orphanRecoveryStaging, "orphan-lock.html"),
    outputHTML: orphanLockHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "orphan-lock", outputDir: orphanLockOutput, outputHTML: orphanLockHTML },
  });
  assert.equal(await readFile(orphanLockHTML, "utf8"), "orphan recovery html", "failed-release current-PID lock was not reclaimed");

  const malformedIntent = join(lockBuildDir, ".desktop-publication-intent-999999999-1-11111111-1111-4111-8111-111111111111.json");
  const orphanRelease = join(lockBuildDir, ".desktop-publication-intent-release-22222222-2222-4222-8222-222222222222.json");
  const youngIntent = join(lockBuildDir, ".desktop-publication-intent-999999999-1-33333333-3333-4333-8333-333333333333.json");
  const liveIntent = join(lockBuildDir, `.desktop-publication-intent-${process.pid}-unknown-66666666-6666-4666-8666-666666666666.json`);
  const intentLookalike = join(lockBuildDir, ".desktop-publication-intent-not-owned.json");
  const intentDirectory = join(lockBuildDir, ".desktop-publication-intent-999999999-1-44444444-4444-4444-8444-444444444444.json");
  const releasedAt = Date.now() - 2_000;
  await Promise.all([
    writeFile(malformedIntent, "{"),
    writeFile(orphanRelease, `${JSON.stringify({ id: "22222222-2222-4222-8222-222222222222", releasedAt })}\n`),
    writeFile(youngIntent, "{"),
    writeFile(liveIntent, "{"),
    writeFile(intentLookalike, "{"),
    mkdir(intentDirectory),
  ]);
  const staleIntentTime = new Date(Date.now() - 2_000);
  await Promise.all([utimes(malformedIntent, staleIntentTime, staleIntentTime), utimes(orphanRelease, staleIntentTime, staleIntentTime), utimes(liveIntent, staleIntentTime, staleIntentTime)]);
  const intentCleanupStaging = join(lockBuildDir, "intent-cleanup-staging");
  const intentCleanupOutput = join(lockBuildDir, "intent-cleanup-output");
  const intentCleanupHTML = join(lockBuildDir, "intent-cleanup.html");
  await mkdir(intentCleanupStaging);
  await Promise.all([writeFile(join(intentCleanupStaging, "brera"), "intent cleanup binary"), writeFile(join(intentCleanupStaging, "intent-cleanup.html"), "intent cleanup html")]);
  await publishDesktop({
    artifacts: [{ name: "brera", staged: join(intentCleanupStaging, "brera") }],
    outputDir: intentCleanupOutput,
    stagedHTML: join(intentCleanupStaging, "intent-cleanup.html"),
    outputHTML: intentCleanupHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, publicationLockDir: lockBuildDir, lock: "intent-cleanup", outputDir: intentCleanupOutput, outputHTML: intentCleanupHTML },
  });
  await assert.rejects(lstat(malformedIntent), { code: "ENOENT" }, "stale malformed publication intent was not reclaimed");
  await assert.rejects(lstat(orphanRelease), { code: "ENOENT" }, "orphaned publication intent release marker was not reclaimed");
  assert.ok((await lstat(youngIntent)).isFile(), "young malformed publication intent was reclaimed without a grace period");
  assert.ok((await lstat(liveIntent)).isFile(), "live malformed publication intent was reclaimed");
  assert.ok((await lstat(intentLookalike)).isFile(), "unowned publication intent lookalike was reclaimed");
  assert.ok((await lstat(intentDirectory)).isDirectory(), "publication intent cleanup removed a directory");
  await Promise.all([rm(youngIntent), rm(liveIntent), rm(intentLookalike), rm(intentDirectory, { recursive: true })]);

  const intentFailureStaging = join(lockBuildDir, "intent-failure-staging");
  const intentFailureOutput = join(lockBuildDir, "intent-failure-output");
  const intentFailureHTML = join(lockBuildDir, "intent-failure.html");
  await mkdir(intentFailureStaging);
  await Promise.all([writeFile(join(intentFailureStaging, "brera"), "intent failure binary"), writeFile(join(intentFailureStaging, "intent-failure.html"), "intent failure html")]);
  let damagedIntent;
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(intentFailureStaging, "brera") }],
      outputDir: intentFailureOutput,
      stagedHTML: join(intentFailureStaging, "intent-failure.html"),
      outputHTML: intentFailureHTML,
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "intent-failure", outputDir: intentFailureOutput, outputHTML: intentFailureHTML },
      async onCommitted() {
        const names = await readdir(lockBuildDir);
        damagedIntent = join(lockBuildDir, names.find((name) => /^\.desktop-publication-intent-[\da-f-]+\.json$/.test(name)));
        await rm(damagedIntent);
        await mkdir(damagedIntent);
      },
    }),
    (error) => error instanceof AggregateError && error.errors.some((inner) => inner?.code === "EISDIR"),
    "intent unlink failure was not reported",
  );
  const releaseMarker = (await readdir(lockBuildDir)).find((name) => /^\.desktop-publication-intent-release-[\da-f-]+\.json$/.test(name));
  assert.ok(releaseMarker, "intent unlink failure did not leave a durable release marker");
  await new Promise((resolve) => setTimeout(resolve, 1_100));
  const intentRecoveryStaging = join(lockBuildDir, "intent-recovery-staging");
  const intentRecoveryOutput = join(lockBuildDir, "intent-recovery-output");
  const intentRecoveryHTML = join(lockBuildDir, "intent-recovery.html");
  await mkdir(intentRecoveryStaging);
  await Promise.all([writeFile(join(intentRecoveryStaging, "brera"), "intent recovery binary"), writeFile(join(intentRecoveryStaging, "intent-recovery.html"), "intent recovery html")]);
  await publishDesktop({
    artifacts: [{ name: "brera", staged: join(intentRecoveryStaging, "brera") }],
    outputDir: intentRecoveryOutput,
    stagedHTML: join(intentRecoveryStaging, "intent-recovery.html"),
    outputHTML: intentRecoveryHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "intent-recovery", outputDir: intentRecoveryOutput, outputHTML: intentRecoveryHTML },
  });
  await rm(damagedIntent, { recursive: true, force: true });
  await rm(join(lockBuildDir, releaseMarker), { force: true });

  const malformedGlobalLock = join(lockBuildDir, ".desktop-publication-build-lock");
  await writeFile(malformedGlobalLock, `${JSON.stringify({ version: 1, pid: 999999999, helperPid: 999999999, token: randomUUID(), createdAt: Date.now() })}\n`);
  const staleTime = new Date(Date.now() - 2_000);
  await utimes(malformedGlobalLock, staleTime, staleTime);
  const malformedGlobalStaging = join(lockBuildDir, "malformed-global-staging");
  const malformedGlobalOutput = join(lockBuildDir, "malformed-global-output");
  const malformedGlobalHTML = join(lockBuildDir, "malformed-global.html");
  await mkdir(malformedGlobalStaging);
  await Promise.all([writeFile(join(malformedGlobalStaging, "brera"), "malformed global binary"), writeFile(join(malformedGlobalStaging, "malformed-global.html"), "malformed global html")]);
  await publishDesktop({
    artifacts: [{ name: "brera", staged: join(malformedGlobalStaging, "brera") }],
    outputDir: malformedGlobalOutput,
    stagedHTML: join(malformedGlobalStaging, "malformed-global.html"),
    outputHTML: malformedGlobalHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "malformed-global", outputDir: malformedGlobalOutput, outputHTML: malformedGlobalHTML },
  });
  await assert.rejects(lstat(malformedGlobalLock), { code: "ENOENT" }, "stale shared publication metadata was not reclaimed");
  assert.ok((await lstat(`${malformedGlobalLock}.guard`)).isFile(), "shared publication guard disappeared");

  const nonEmptyGlobalLock = join(lockBuildDir, ".desktop-publication-build-lock");
  const nonEmptyLockSentinel = join(nonEmptyGlobalLock, "keep");
  await mkdir(nonEmptyGlobalLock);
  await writeFile(nonEmptyLockSentinel, "manual recovery");
  await utimes(nonEmptyGlobalLock, staleTime, staleTime);
  await assert.rejects(
    publishDesktop({
      artifacts: [],
      outputDir: join(lockBuildDir, "non-empty-lock-output"),
      stagedHTML: join(lockBuildDir, "non-empty-lock.html"),
      outputHTML: join(lockBuildDir, "non-empty-lock.html"),
      journalDir: lockBuildDir,
      recoverySettings: { ...lockSettings, lock: "non-empty-lock", outputDir: join(lockBuildDir, "non-empty-lock-output"), outputHTML: join(lockBuildDir, "non-empty-lock.html") },
    }),
    /requires manual recovery/,
    "non-empty malformed lock was reclaimed automatically",
  );
  assert.equal(await readFile(nonEmptyLockSentinel, "utf8"), "manual recovery", "non-empty malformed lock lost user data");
  await rm(nonEmptyGlobalLock, { recursive: true, force: true });

  const crossRootA = join(lockBuildDir, "cross-root-a");
  const crossRootB = join(lockBuildDir, "cross-root-b");
  const crossLockOne = "cross-root-one";
  const crossLockTwo = "cross-root-two";
  await Promise.all([mkdir(crossRootA), mkdir(crossRootB)]);
  const crossAStaging = join(lockBuildDir, "cross-a-staging");
  const crossBStaging = join(lockBuildDir, "cross-b-staging");
  await Promise.all([mkdir(crossAStaging), mkdir(crossBStaging)]);
  await Promise.all([
    writeFile(join(crossAStaging, "brera"), "cross a binary"),
    writeFile(join(crossAStaging, "cross-a.html"), "cross a html"),
    writeFile(join(crossBStaging, "brera-player"), "cross b binary"),
    writeFile(join(crossBStaging, "cross-b.html"), "cross b html"),
  ]);
  const crossAHTML = join(lockBuildDir, "cross-a.html");
  const crossAOutput = join(lockBuildDir, "cross-a-output");
  const crossBHTML = join(lockBuildDir, "cross-b.html");
  const crossBOutput = join(lockBuildDir, "cross-b-output");
  const crossAIdentity = async (path) => path === crossAHTML
    ? { key: "a", buildDir: lockBuildDir, lock: crossLockOne }
    : { key: "b", buildDir: lockBuildDir, lock: crossLockTwo };
  const crossBIdentity = async (path) => path === crossBHTML
    ? { key: "b", buildDir: lockBuildDir, lock: crossLockOne }
    : { key: "a", buildDir: lockBuildDir, lock: crossLockTwo };
  let releaseCrossA;
  let crossACommitted;
  const crossACommittedPromise = new Promise((resolve) => { crossACommitted = resolve; });
  const crossAPublish = publishDesktop({
    artifacts: [{ name: "brera", staged: join(crossAStaging, "brera") }],
    outputDir: crossAOutput,
    stagedHTML: join(crossAStaging, "cross-a.html"),
    outputHTML: crossAHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "cross-a", outputDir: crossAOutput, outputHTML: crossAHTML, publicationLockDir: crossRootA, publicationLockIdentity: crossAIdentity },
    async onCommitted() {
      crossACommitted();
      await new Promise((resolve) => { releaseCrossA = resolve; });
    },
  });
  await crossACommittedPromise;
  let crossBRenameStarted = false;
  const crossBPublish = publishDesktop({
    artifacts: [{ name: "brera-player", staged: join(crossBStaging, "brera-player") }],
    outputDir: crossBOutput,
    stagedHTML: join(crossBStaging, "cross-b.html"),
    outputHTML: crossBHTML,
    journalDir: lockBuildDir,
    recoverySettings: { ...lockSettings, lock: "cross-b", binary: "brera-player", allName: "brera-player", outputDir: crossBOutput, outputHTML: crossBHTML, publicationLockDir: crossRootB, publicationLockIdentity: crossBIdentity },
    async renameFile(source, destination) {
      crossBRenameStarted = true;
      await rename(source, destination);
    },
  });
  try {
    const crossDeadline = Date.now() + 10_000;
    while ((await readdir(lockBuildDir)).filter((name) => name.startsWith(".desktop-publication-intent-") && name.endsWith(".json")).length < 2) {
      if (Date.now() >= crossDeadline) throw new Error("second publisher did not register its intent");
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(crossBRenameStarted, false, "separate publication roots bypassed shared inner resources");
  } finally {
    releaseCrossA();
  }
  await Promise.all([crossAPublish, crossBPublish]);

  {
    const sharedDir = join(lockBuildDir, "shared-destination");
    await mkdir(sharedDir);
    const sharedOutput = join(sharedDir, "bin");
    const sharedHTML = join(sharedDir, "brera.html");
    const sharedA = join(lockBuildDir, "shared-staging-a");
    const sharedB = join(lockBuildDir, "shared-staging-b");
    await Promise.all([mkdir(sharedA), mkdir(sharedB)]);
    await Promise.all([writeFile(join(sharedA, "brera"), "first"), writeFile(join(sharedA, "brera.html"), "first html"), writeFile(join(sharedB, "brera"), "second"), writeFile(join(sharedB, "brera.html"), "second html")]);
    let releaseFirst;
    let firstCommitted;
    const firstCommittedPromise = new Promise((resolve) => { firstCommitted = resolve; });
    const firstPublish = publishDesktop({
      artifacts: [{ name: "brera", staged: join(sharedA, "brera") }], outputDir: sharedOutput, stagedHTML: join(sharedA, "brera.html"), outputHTML: sharedHTML,
      journalDir: crossRootA, recoverySettings: { ...lockSettings, publicationLockDir: crossRootA, outputDir: sharedOutput, outputHTML: sharedHTML },
      async onCommitted() { firstCommitted(); await new Promise((resolve) => { releaseFirst = resolve; }); },
    });
    await firstCommittedPromise;
    let secondRenameStarted = false;
    const secondPublish = publishDesktop({
      artifacts: [{ name: "brera", staged: join(sharedB, "brera") }], outputDir: sharedOutput, stagedHTML: join(sharedB, "brera.html"), outputHTML: sharedHTML,
      journalDir: crossRootB, recoverySettings: { ...lockSettings, publicationLockDir: crossRootB, outputDir: sharedOutput, outputHTML: sharedHTML },
      async renameFile(source, destination) { secondRenameStarted = true; await rename(source, destination); },
    });
    try {
      const deadline = Date.now() + 10_000;
      while ((await readdir(sharedDir)).filter((name) => name.startsWith(".desktop-publication-intent-") && name.endsWith(".json")).length < 2) {
        if (Date.now() >= deadline) throw new Error("second shared-output publisher did not register its intent");
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      assert.equal(secondRenameStarted, false, "publisher replaced shared outputs before the first finished");
    } finally {
      releaseFirst();
    }
    await Promise.all([firstPublish, secondPublish]);
    assert.equal(await readFile(join(sharedOutput, "brera"), "utf8"), "second");
    assert.equal(await readFile(sharedHTML, "utf8"), "second html");
  }

  const windowsOutput = join(directory, "windows-output");
  const windowsBackup = join(windowsOutput, ".test-brera.exe-backup-stale");
  await mkdir(windowsBackup, { recursive: true });
  await writeFile(join(windowsBackup, "previous"), "windows binary");
  await recoverOrphans({ ...lockSettings, binary: "brera", allName: "brera", outputDir: windowsOutput, outputHTML: join(directory, "windows.html") });
  assert.equal(await readFile(join(windowsOutput, "brera.exe"), "utf8"), "windows binary", "Windows executable backup was not recovered");

  const staleProbe = join(lockBuildDir, ".desktop-case-probe-999999999-unknown-stale");
  const liveProbe = join(lockBuildDir, `.desktop-case-probe-${process.pid}-unknown-live`);
  await Promise.all([mkdir(staleProbe), mkdir(liveProbe)]);
  await recoverOrphans(lockSettings);
  await assert.rejects(lstat(staleProbe), { code: "ENOENT" }, "confirmed-dead case probe was not reclaimed");
  assert.ok((await lstat(liveProbe)).isDirectory(), "live case probe was reclaimed");
  await rm(liveProbe, { recursive: true, force: true });

  const darwinStartTime = "Mon Sep 29 20:22:00 2025";
  const darwinIdentitySettings = {
    ...lockSettings,
    lock: "darwin-identity",
    outputDir: join(lockBuildDir, "darwin-identity-output"),
    outputHTML: join(lockBuildDir, "darwin-identity.html"),
    processStartTime: async (pid) => pid === process.pid ? darwinStartTime : null,
    processIsRunning: (pid) => pid === process.pid,
  };
  const darwinStaging = join(lockBuildDir, "darwin-identity-staging");
  const darwinOutput = darwinIdentitySettings.outputDir;
  const darwinHTML = darwinIdentitySettings.outputHTML;
  await mkdir(darwinStaging);
  await Promise.all([
    writeFile(join(darwinStaging, "brera"), "darwin binary"),
    writeFile(join(darwinStaging, "brera.html"), "darwin html"),
  ]);
  let darwinIntentName;
  let darwinIntent;
  await withBuildLock(darwinIdentitySettings, async () => {
    await publishDesktop({
      artifacts: [{ name: "brera", staged: join(darwinStaging, "brera") }],
      outputDir: darwinOutput,
      stagedHTML: join(darwinStaging, "brera.html"),
      outputHTML: darwinHTML,
      journalDir: lockBuildDir,
      recoverySettings: darwinIdentitySettings,
      async renameFile(source, destination) {
        if (!darwinIntentName) {
          darwinIntentName = (await readdir(lockBuildDir)).find((name) => name.startsWith(".desktop-publication-intent-"));
          darwinIntent = darwinIntentName == null ? null : JSON.parse(await readFile(join(lockBuildDir, darwinIntentName), "utf8"));
        }
        await rename(source, destination);
      },
    });
  });
  assert.ok(darwinIntentName, "Darwin publication intent was not created");
  assert.match(darwinIntentName, /-hex[0-9a-f]+-[\da-f-]+\.json$/iu, "Darwin start time was not encoded in the filename");
  assert.doesNotMatch(darwinIntentName, /[: ]/u, "Darwin publication intent filename contains raw date separators");
  assert.equal(darwinIntent?.startTime, darwinStartTime, "encoded publication intent changed the stored identity");
  const encodedDarwinProbe = join(lockBuildDir, `.desktop-case-probe-${process.pid}-hex${Buffer.from(darwinStartTime, "utf8").toString("hex")}-encoded`);
  const unknownDarwinProbe = join(lockBuildDir, `.desktop-case-probe-${process.pid}-not-a-start-time-unknown`);
  const deadEncodedDarwinProbe = join(lockBuildDir, `.desktop-case-probe-999999999-hex${Buffer.from(darwinStartTime, "utf8").toString("hex")}-dead`);
  await Promise.all([mkdir(encodedDarwinProbe), mkdir(unknownDarwinProbe), mkdir(deadEncodedDarwinProbe)]);
  await recoverOrphans(darwinIdentitySettings);
  assert.ok((await lstat(encodedDarwinProbe)).isDirectory(), "encoded Darwin case probe was reclaimed while its owner was live");
  assert.ok((await lstat(unknownDarwinProbe)).isDirectory(), "unrecognized Darwin case probe was reclaimed while its owner was live");
  await Promise.all([
    assert.rejects(lstat(deadEncodedDarwinProbe), { code: "ENOENT" }),
    rm(encodedDarwinProbe, { recursive: true, force: true }),
    rm(unknownDarwinProbe, { recursive: true, force: true }),
  ]);

  const deadEncodedIntent = join(lockBuildDir, `.desktop-publication-intent-999999999-hex${Buffer.from(darwinStartTime, "utf8").toString("hex")}-88888888-8888-4888-8888-888888888888.json`);
  await writeFile(deadEncodedIntent, "{");
  const oldDarwinIntent = new Date(Date.now() - 2_000);
  await utimes(deadEncodedIntent, oldDarwinIntent, oldDarwinIntent);
  await withBuildLock(darwinIdentitySettings, async () => {});
  await Promise.all([
    assert.rejects(lstat(deadEncodedIntent), { code: "ENOENT" }),
  ]);

  const malformedLock = join(lockBuildDir, ".test-build-lock");
  await writeFile(malformedLock, `${JSON.stringify({ version: 1, pid: 999999999, helperPid: 999999999, token: randomUUID(), createdAt: Date.now() })}\n`);
  const old = new Date(Date.now() - 2_000);
  await utimes(malformedLock, old, old);
  await withBuildLock(lockSettings, async () => {});
  await assert.rejects(lstat(malformedLock), { code: "ENOENT" }, "stale build lock metadata was not reclaimed");
  if (process.platform === "linux") {
    await writeFile(malformedLock, `${JSON.stringify({ version: 1, pid: process.pid, helperPid: 999999999, token: randomUUID(), startTime: "not-this-process", createdAt: Date.now() })}\n`);
    await withBuildLock(lockSettings, async () => {});
    await assert.rejects(lstat(malformedLock), { code: "ENOENT" }, "reused PID build lock was not reclaimed");
  }
  const identityUnavailableLock = join(lockBuildDir, ".identity-build-lock");
  await writeFile(identityUnavailableLock, `${JSON.stringify({ pid: process.pid, startTime: null, createdAt: 0 })}\n`);
  await utimes(identityUnavailableLock, new Date(0), new Date(0));
  const identitySettings = {
    ...lockSettings,
    lock: "identity",
    lockLeaseMs: 100,
    processStartTime: async () => null,
    processIsRunning: (pid) => pid === process.pid,
  };
  await assert.rejects(
    withBuildLock(identitySettings, async () => {}),
    /owner identity requires manual recovery/,
    "expired live lock without process identity was reclaimed by age",
  );
  await rm(identityUnavailableLock, { force: true });

  let releaseIdentity;
  let identityOwnerEntered;
  const identityOwnerEnteredPromise = new Promise((resolve) => { identityOwnerEntered = resolve; });
  const identityOwner = withBuildLock(identitySettings, async () => {
    identityOwnerEntered();
    await new Promise((resolve) => { releaseIdentity = resolve; });
  });
  await identityOwnerEnteredPromise;
  let identityWaiterEntered = false;
  const identityWaiter = withBuildLock(identitySettings, async () => { identityWaiterEntered = true; });
  await new Promise((resolve) => setTimeout(resolve, 250));
  assert.equal(identityWaiterEntered, false, "heartbeat lease reclaimed a live lock without process identity");
  releaseIdentity();
  await Promise.all([identityOwner, identityWaiter]);
  assert.equal(identityWaiterEntered, true, "heartbeat lease did not release the waiting build");

  const heartbeatSettings = {
    ...identitySettings,
    lock: "heartbeat-failure",
    lockHeartbeat: async () => { throw new Error("injected heartbeat I/O failure"); },
  };
  let heartbeatOwnerEntered;
  const heartbeatOwnerEnteredPromise = new Promise((resolve) => { heartbeatOwnerEntered = resolve; });
  let heartbeatActive = 0;
  let heartbeatMaxActive = 0;
  const heartbeatOwner = withBuildLock(heartbeatSettings, async (signal) => {
    heartbeatActive += 1;
    heartbeatMaxActive = Math.max(heartbeatMaxActive, heartbeatActive);
    heartbeatOwnerEntered();
    try {
      await new Promise((resolve, reject) => {
        const abort = () => reject(signal.reason);
        if (signal.aborted) abort();
        else signal.addEventListener("abort", abort, { once: true });
      });
    } finally {
      heartbeatActive -= 1;
    }
  });
  await heartbeatOwnerEnteredPromise;
  let heartbeatWaiterEntered = false;
  const heartbeatWaiter = withBuildLock(heartbeatSettings, async () => {
    heartbeatActive += 1;
    heartbeatMaxActive = Math.max(heartbeatMaxActive, heartbeatActive);
    heartbeatWaiterEntered = true;
    heartbeatActive -= 1;
  });
  await assert.rejects(heartbeatOwner, /desktop build lock heartbeat failed/);
  await heartbeatWaiter;
  assert.equal(heartbeatWaiterEntered, true, "heartbeat failure did not release the waiting build after owner abort");
  assert.equal(heartbeatMaxActive, 1, "heartbeat failure allowed overlapping build actions");
} finally {
  await Promise.all([rm(directory, { recursive: true, force: true }), rm(outside, { recursive: true, force: true })]);
}

console.log("desktop build publication ok");
