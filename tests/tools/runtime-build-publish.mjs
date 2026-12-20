import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { access, link, lstat, mkdir, readFile, readdir, rename, rm, symlink, utimes, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { cleanupRotatedRuntimeBuildLocks, execRuntimeCommand, inheritedRuntimeBuildLockClaimed, inheritedRuntimeBuildLockToken, isReleaseBuild, isRuntimeBuildMain, optimizationCacheInput, publishRuntimeGeneration, recoverRuntimePublication, runtimeArtifactDigest, runtimeArtifacts, runtimeBuildConfiguration, runtimeCargoEnvironment, runtimeCargoTarget, runtimeWasmCargoConfiguration, runtimeWasmOptFlags, validateInheritedGenericBuildLock } from "../../tools/build-runtime.mjs";

const exec = promisify(execFile);
const root = resolve(import.meta.dirname, "../..");
const temporary = await makeWorkspaceTemp("brera-runtime-build-");
const base = {
  ...process.env,
  TMPDIR: temporary,
  CARGO_BUILD_JOBS: "2",
};
const exists = async (path) => await access(path).then(() => true, () => false);
const focused = process.argv.slice(2).includes("--focused");
const currentEntries = async (directory, id, entries) => Promise.all(entries.map(async (entry) => {
  const destination = join(directory, entry.name);
  const backup = `${destination}.previous-${id}`;
  const backupEntry = await lstat(backup).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
  const originalDigest = backupEntry
    ? backupEntry.isSymbolicLink() ? "0".repeat(64) : await runtimeArtifactDigest(backup)
    : entry.backedUp ? "0".repeat(64) : await exists(destination) ? await runtimeArtifactDigest(destination) : null;
  return { ...entry, rollback: "pending", originalDigest };
}));
if (process.argv.slice(2).some((argument) => argument !== "--focused")) {
  throw new Error("usage: node tests/tools/runtime-build-publish.mjs [--focused]");
}

try {
  assert.equal(isReleaseBuild("0"), false);
  assert.equal(isReleaseBuild("1"), true);
  assert.equal(isReleaseBuild("true"), false);
  assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: "build/runtime/.build-lock" }), true);
  assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: "build/app/.build-lock" }), false);
  assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_RUNTIME_BUILD_LOCK_HELD: "1" }), false);
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic", BRERA_BUILD_LOCK_PATH: "build/runtime/.build-lock" }), "generic");
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic", BRERA_BUILD_LOCK_PATH: "build/app/.build-lock" }), null);
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic" }), null);
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_RUNTIME_BUILD_LOCK_HELD: "1", BRERA_RUNTIME_BUILD_LOCK_TOKEN: "runtime", BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic", BRERA_BUILD_LOCK_PATH: "build/runtime/.build-lock" }), "generic");
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_RUNTIME_BUILD_LOCK_HELD: "1", BRERA_RUNTIME_BUILD_LOCK_TOKEN: "runtime", BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic", BRERA_BUILD_LOCK_PATH: "build/app/.build-lock" }), "runtime");
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_RUNTIME_BUILD_LOCK_HELD: "1", BRERA_RUNTIME_BUILD_LOCK_TOKEN: "runtime" }), "runtime");
  assert.equal(inheritedRuntimeBuildLockToken({ BRERA_RUNTIME_BUILD_LOCK_HELD: "1", BRERA_RUNTIME_BUILD_LOCK_TOKEN: "stale", BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "generic", BRERA_BUILD_LOCK_PATH: "build/runtime/.build-lock" }), "generic");
  const projectAlias = join(temporary, "project-alias");
  try {
    await symlink(root, projectAlias);
  } catch (error) {
    if (process.platform !== "win32" || !["EPERM", "EACCES"].includes(error?.code)) throw error;
  }
  if (await exists(projectAlias)) {
    const aliasedLock = join(projectAlias, "build/runtime/.build-lock");
    assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: aliasedLock }), true);
    assert.equal(inheritedRuntimeBuildLockToken({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "alias", BRERA_BUILD_LOCK_PATH: aliasedLock }), "alias");
    assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: `${aliasedLock}/nested` }), false);
  }
  const runtimeLock = join(root, "build/runtime/.build-lock");
  const hardlinkAlias = join(temporary, "runtime-build-lock-hardlink");
  const hardlinkTestContents = Buffer.from("hardlink identity test\n");
  let previousRuntimeLock = null;
  let createdRuntimeLock = false;
  try {
    previousRuntimeLock = await readFile(runtimeLock);
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
  let linkedRuntimeLock = false;
  try {
    if (previousRuntimeLock === null) {
      try {
        await writeFile(runtimeLock, hardlinkTestContents, { flag: "wx" });
        createdRuntimeLock = true;
      } catch (error) {
        if (error?.code !== "EEXIST") throw error;
        previousRuntimeLock = await readFile(runtimeLock);
      }
    }
    try {
      await link(runtimeLock, hardlinkAlias);
      linkedRuntimeLock = true;
    } catch (error) {
      if (!["EXDEV", "EPERM", "EACCES"].includes(error?.code)) throw error;
    }
    if (linkedRuntimeLock) {
      assert.equal(inheritedRuntimeBuildLockClaimed({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: hardlinkAlias }), true);
      assert.equal(inheritedRuntimeBuildLockToken({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: hardlinkAlias, BRERA_BUILD_LOCK_TOKEN: "hardlink" }), "hardlink");
    }
  } finally {
    await rm(hardlinkAlias, { force: true });
    if (createdRuntimeLock) {
      const currentRuntimeLock = await readFile(runtimeLock).catch((error) => {
        if (error?.code === "ENOENT") return null;
        throw error;
      });
      if (currentRuntimeLock?.equals(hardlinkTestContents)) {
        await rm(runtimeLock, { force: true });
      }
    }
  }
  await assert.rejects(validateInheritedGenericBuildLock({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: "missing-path" }), /build lock ownership lost/);
  await assert.rejects(validateInheritedGenericBuildLock({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: "build/runtime/.build-lock" }), /build lock ownership lost/);
  const invalidInheritedLock = join(temporary, "invalid-inherited.lock");
  await writeFile(invalidInheritedLock, `${JSON.stringify({ pid: -1, token: "foreign", createdAt: Date.now() })}\n`);
  const rejectClaim = async (environment) => await assert.rejects(
    exec(process.execPath, ["tools/build-runtime.mjs", "--recover-only"], {
      cwd: root,
      env: { ...base, BRERA_RUNTIME_BUILD_LOCK_HELD: "", ...environment },
      timeout: 5_000,
    }),
    /build lock ownership lost/,
  );
  await rejectClaim({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: "", BRERA_BUILD_LOCK_TOKEN: "claimed" });
  await rejectClaim({ BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_PATH: invalidInheritedLock, BRERA_BUILD_LOCK_TOKEN: "foreign" });
  assert.equal(runtimeCargoTarget("/repo", {}), resolve("/repo/target"));
  assert.equal(runtimeCargoTarget("/repo", { CARGO_TARGET_DIR: "custom-target" }), resolve("/repo/custom-target"));
  assert.equal(runtimeCargoTarget("/repo", { CARGO_TARGET_DIR: "/external/target" }), resolve("/external/target"));
  assert.deepEqual(runtimeCargoEnvironment({ CARGO_TARGET_DIR: "ambient", KEEP: "1" }, "/resolved/target"), { CARGO_TARGET_DIR: "/resolved/target", KEEP: "1" });
  const sysroot = resolve("/repo/rust tools/stable");
  const rustMapping = `--remap-path-prefix=${sysroot}=/rust`;
  const pathConfiguration = runtimeWasmCargoConfiguration({ CARGO_HOME: "/cargo home", KEEP: "1" }, "/target", sysroot, "/repo");
  assert.equal(pathConfiguration.env.KEEP, "1");
  assert.equal(pathConfiguration.env.CARGO_ENCODED_RUSTFLAGS, undefined, "default remapping must not replace configured Cargo flags");
  const pathFlags = JSON.parse(pathConfiguration.args[1].slice("target.wasm32-unknown-unknown.rustflags=".length));
  assert.ok(pathFlags.includes(`--remap-path-prefix=${resolve("/cargo home")}=/cargo`));
  assert.ok(pathFlags.indexOf(rustMapping) > pathFlags.indexOf(`--remap-path-prefix=${resolve("/repo")}=/brera`));
  const encodedConfiguration = runtimeWasmCargoConfiguration({ CARGO_HOME: "/cargo home", CARGO_ENCODED_RUSTFLAGS: '--cfg\x1ffeature="a b"', RUSTFLAGS: "--ignored" }, "/target", sysroot, "/repo");
  const encodedFlags = encodedConfiguration.env.CARGO_ENCODED_RUSTFLAGS.split("\x1f");
  assert.deepEqual(encodedFlags.slice(0, 2), ["--cfg", 'feature="a b"']);
  assert.ok(!encodedFlags.includes("--ignored"));
  assert.ok(encodedFlags.includes(`--remap-path-prefix=${resolve("/cargo home")}=/cargo`));
  assert.ok(encodedFlags.includes(rustMapping));
  const plainConfiguration = runtimeWasmCargoConfiguration({ RUSTFLAGS: "  --cfg feature=\"custom\"  " }, "/target", sysroot, "/repo");
  assert.deepEqual(plainConfiguration.env.CARGO_ENCODED_RUSTFLAGS.split("\x1f").slice(0, 2), ["--cfg", 'feature="custom"']);
  assert.deepEqual(runtimeWasmOptFlags({ BRERA_WASM_OPT_LEVEL: "-Oz" }), ["--enable-bulk-memory", "--enable-nontrapping-float-to-int", "-Oz"]);
  assert.throws(() => runtimeWasmOptFlags({ BRERA_WASM_OPT_LEVEL: "-O1" }), /BRERA_WASM_OPT_LEVEL/);
  const debugConfiguration = runtimeBuildConfiguration({ environment: { BRERA_RELEASE: "0", BRERA_WASM_OPT_LEVEL: "-O2", CARGO_TARGET_DIR: "custom-target" } });
  assert.equal(debugConfiguration.releaseBuild, false);
  assert.match(debugConfiguration.cargoTargetDir, /custom-target[/\\]brera-worktrees[/\\][0-9a-f]{24}$/u);
  assert.equal(debugConfiguration.releaseWasm, join(debugConfiguration.cargoTargetDir, "wasm32-unknown-unknown/release/brera_wasm.wasm"));
  assert.deepEqual(debugConfiguration.wasmOptFlags, ["--enable-bulk-memory", "--enable-nontrapping-float-to-int", "-O2"]);
  const releaseConfiguration = runtimeBuildConfiguration({ environment: { BRERA_RELEASE: "1", CARGO_TARGET_DIR: "release-target" } });
  assert.equal(releaseConfiguration.releaseBuild, true);
  assert.notEqual(debugConfiguration.releaseBuild, releaseConfiguration.releaseBuild);
  const largeOutput = await execRuntimeCommand(process.execPath, ["-e", "process.stdout.write('x'.repeat(2 * 1024 * 1024))"]);
  assert.equal(largeOutput.stdout.length, 2 * 1024 * 1024);
  const cancelCommand = new AbortController();
  const running = execRuntimeCommand(process.execPath, ["-e", "setInterval(() => {}, 30000)"], { signal: cancelCommand.signal });
  setTimeout(() => cancelCommand.abort(new Error("runtime command cancelled")), 50);
  await assert.rejects(running, /runtime command cancelled/);
  if (process.platform === "linux") {
    const pidFile = join(temporary, "runtime-command-child.pid");
    const nested = "const { spawn } = require('node:child_process'); const fs = require('node:fs'); const c = spawn(process.execPath, ['-e', 'setInterval(() => {}, 30000)'], { stdio: 'inherit' }); fs.writeFileSync(process.argv[1], String(c.pid)); setInterval(() => {}, 30000);";
    const controller = new AbortController();
    const command = execRuntimeCommand(process.execPath, ["-e", nested, pidFile], { signal: controller.signal });
    let pid;
    try {
      for (let attempt = 0; attempt < 100 && !pid; attempt += 1) {
        pid = Number(await readFile(pidFile, "utf8").catch(() => ""));
        if (!pid) await new Promise((resolve) => setTimeout(resolve, 20));
      }
      assert.ok(pid, "nested runtime command did not start");
      controller.abort(new Error("nested runtime command cancelled"));
      await assert.rejects(command, /nested runtime command cancelled/);
      const status = await readFile(`/proc/${pid}/stat`, "utf8").catch(() => "");
      assert.ok(!status || status.slice(status.lastIndexOf(") ") + 2).startsWith("Z"), "nested runtime command survived cancellation");
    } finally {
      controller.abort();
      if (pid) try { process.kill(pid, "SIGKILL"); } catch {}
    }
  }
  const runtimeBuildPath = join(root, "tools/build-runtime.mjs");
  if (process.platform === "linux") {
    const mockPath = join(temporary, "runtime-process-reuse.mjs");
    await build({
      entryPoints: [runtimeBuildPath],
      outfile: mockPath,
      bundle: true,
      platform: "node",
      format: "esm",
      packages: "external",
      plugins: [{
        name: "runtime-process-reuse",
        setup(api) {
          api.onResolve({ filter: /^esbuild$/ }, () => ({ path: import.meta.resolve("esbuild"), external: true }));
          api.onResolve({ filter: /^node:child_process$/ }, (args) => args.importer === runtimeBuildPath ? { path: "child", namespace: "reuse" } : null);
          api.onResolve({ filter: /^\.\/process-files\.mjs$/ }, (args) => args.importer === runtimeBuildPath ? { path: "files", namespace: "reuse" } : null);
          api.onLoad({ filter: /.*/, namespace: "reuse" }, (args) => ({
            loader: "js",
            contents: args.path === "child"
              ? `export function execFile() {} execFile[Symbol.for("nodejs.util.promisify.custom")] = async () => ({ stdout: (globalThis.__runtimeReuseParent ?? process.pid) + " T\\n", stderr: "" });`
              : `export const durableRename = () => {}; export const ownerStatus = () => {}; export const processIsRunning = () => true; export const processScope = async () => null; export const syncDirectory = async () => {}; export const syncFile = async () => {}; export const portableProcessStartTime = async () => ++globalThis.__runtimeReuseReads === 1 ? "old" : globalThis.__runtimeReuseNull ? null : "new";`,
          }));
        },
      }],
    });
    const { terminateRuntimeCommand } = await import(pathToFileURL(mockPath).href);
    const signals = [];
    const originalKill = process.kill;
    globalThis.__runtimeReuseReads = 0;
    globalThis.__runtimeReuseParent = process.pid + 100;
    process.kill = (pid, signal) => {
      if (pid === 42424) { signals.push(signal); return true; }
      return originalKill(pid, signal);
    };
    try {
      await assert.rejects(terminateRuntimeCommand({ pid: 42424 }), /build process changed/);
      assert.deepEqual(signals, ["SIGSTOP", "SIGCONT"]);
      signals.length = 0;
      globalThis.__runtimeReuseReads = 0;
      globalThis.__runtimeReuseNull = true;
      globalThis.__runtimeReuseParent = process.pid;
      await assert.rejects(terminateRuntimeCommand({ pid: 42424 }), /build process changed/);
      assert.deepEqual(signals, ["SIGSTOP", "SIGCONT"]);
    } finally {
      process.kill = originalKill;
      delete globalThis.__runtimeReuseReads;
      delete globalThis.__runtimeReuseNull;
      delete globalThis.__runtimeReuseParent;
    }
  }
  const runtimeBuildLink = join(temporary, "build-runtime-link.mjs");
  let linkedRuntimeBuild = true;
  try {
    await symlink(runtimeBuildPath, runtimeBuildLink);
  } catch (error) {
    if (process.platform !== "win32" || !["EPERM", "EACCES"].includes(error?.code)) throw error;
    linkedRuntimeBuild = false;
  }
  if (linkedRuntimeBuild) {
    assert.equal(await isRuntimeBuildMain(runtimeBuildPath, runtimeBuildLink), true);
    await assert.rejects(exec(process.execPath, [runtimeBuildLink, "--invalid"]), /usage: node tools\/build-runtime\.mjs/);
  }
  assert.notEqual(
    optimizationCacheInput(Buffer.from("wasm"), Buffer.from("package"), Buffer.from("optimizer-a"), ["-O3"]),
    optimizationCacheInput(Buffer.from("wasm"), Buffer.from("package"), Buffer.from("optimizer-b"), ["-O3"]),
  );
  const rotatedLocks = join(temporary, "rotated-locks");
  await mkdir(rotatedLocks);
  const deadRotated = join(rotatedLocks, `.build-lock.stale-${randomUUID()}`);
  const liveRotated = join(rotatedLocks, `.build-lock.stale-${randomUUID()}`);
  const malformedRotated = join(rotatedLocks, `.build-lock.stale-${randomUUID()}`);
  const directoryRotated = join(rotatedLocks, `.build-lock.stale-${randomUUID()}`);
  await Promise.all([
    writeFile(deadRotated, `${JSON.stringify({ pid: 999999999, startTime: "dead", token: randomUUID(), createdAt: Date.now() })}\n`),
    writeFile(liveRotated, `${JSON.stringify({ pid: process.pid, startTime: "live", token: randomUUID(), createdAt: Date.now() })}\n`),
    writeFile(malformedRotated, "{}\n"),
    mkdir(directoryRotated),
  ]);
  await utimes(deadRotated, new Date(0), new Date(0));
  await cleanupRotatedRuntimeBuildLocks(rotatedLocks, {
    processIsRunning: (pid) => pid === process.pid,
    processStartTime: async (pid) => pid === process.pid ? "live" : null,
  });
  await assert.rejects(access(deadRotated), { code: "ENOENT" });
  await Promise.all([access(liveRotated), access(malformedRotated), access(directoryRotated)]);
  if (!focused) {
    const debug = exec(process.execPath, ["tools/build-runtime.mjs"], {
      cwd: root,
      env: { ...base, BRERA_RELEASE: "0", BRERA_RUNTIME_BUILD_LOCK_HELD: "1", BRERA_RUNTIME_BUILD_LOCK_TOKEN: "invalid", BRERA_RUNTIME_BUILD_DELAY_MS: "250" },
    });
    for (let index = 0; index < 1_000 && !(await exists(join(root, "build/runtime/.build-lock"))); index += 1) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(await exists(join(root, "build/runtime/.build-lock")), true, "runtime build did not acquire its lock");
    const release = exec(process.execPath, ["tools/build-runtime.mjs"], {
      cwd: root,
      env: { ...base, BRERA_RELEASE: "1", BRERA_RUNTIME_BUILD_LOCK_HELD: "" },
    });
    await Promise.all([debug, release]);
    const [worker, ui] = await Promise.all([
      readFile(join(root, "build/runtime/worker.js"), "utf8"),
      readFile(join(root, "build/runtime/ui.js"), "utf8"),
    ]);
    const sourceMap = (source) => source.includes("sourceMappingURL=data:");
    assert.equal(sourceMap(worker), sourceMap(ui), "runtime publication mixed worker and UI variants");
    assert.equal(await exists(join(root, "build/runtime/.build-lock")), false, "runtime build lock metadata leaked");
    assert.equal(await exists(join(root, "build/runtime/.build-lock.guard")), true, "runtime build guard disappeared");
  }

  const publication = join(temporary, "publication");
  const staging = join(temporary, "publication-staging");
  await writeGeneration(publication, "old");
  await writeGeneration(staging, "new");
  let published = 0;
  await assert.rejects(
    publishRuntimeGeneration(publication, staging, {
      async renameFile(source, destination) {
        if (source.startsWith(staging) && destination.startsWith(publication) && ++published === 3) {
          throw new Error("injected publication failure");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /injected publication failure/,
  );
  await assertGeneration(publication, "old");

  const postCommitOwnershipLoss = join(temporary, "post-commit-ownership-loss");
  const postCommitOwnershipLossStaging = join(temporary, "post-commit-ownership-loss-staging");
  await writeGeneration(postCommitOwnershipLoss, "old");
  await writeGeneration(postCommitOwnershipLossStaging, "new");
  const postCommitController = new AbortController();
  const postCommitJournal = join(postCommitOwnershipLoss, ".runtime-publish-transaction.json");
  let committedJournalDurable = false;
  await assert.rejects(
    publishRuntimeGeneration(postCommitOwnershipLoss, postCommitOwnershipLossStaging, {
      signal: postCommitController.signal,
      async syncFile() {},
      async syncDirectory(path) {
        if (committedJournalDurable || path !== postCommitOwnershipLoss || !(await exists(postCommitJournal))) return;
        const state = JSON.parse(await readFile(postCommitJournal, "utf8"));
        if (state.phase === "committed") {
          committedJournalDurable = true;
          postCommitController.abort("simulated runtime lock loss after commit");
        }
      },
    }),
    /simulated runtime lock loss after commit/,
  );
  assert.equal(committedJournalDurable, true, "ownership-loss fixture did not observe the durable committed journal");
  const postCommitState = JSON.parse(await readFile(postCommitJournal, "utf8"));
  assert.equal(postCommitState.phase, "committed");
  for (const entry of postCommitState.entries) {
    await access(`${join(postCommitOwnershipLoss, entry.name)}.previous-${postCommitState.id}`);
  }

  const resumablePublication = join(temporary, "resumable-publication");
  const resumableStaging = join(temporary, "resumable-staging");
  await writeGeneration(resumablePublication, "old");
  await writeGeneration(resumableStaging, "new");
  let resumablePublishes = 0;
  let interruptedRollback = false;
  await assert.rejects(
    publishRuntimeGeneration(resumablePublication, resumableStaging, {
      async renameFile(source, destination) {
        if (source.startsWith(resumableStaging) && destination.startsWith(resumablePublication) && ++resumablePublishes === 3) {
          throw new Error("injected resumable publication failure");
        }
        if (!interruptedRollback && source.includes(".previous-") && destination.startsWith(resumablePublication)) {
          interruptedRollback = true;
          await rename(source, destination);
          throw new Error("injected rollback interruption");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /injected rollback interruption/,
  );
  const resumableJournal = JSON.parse(await readFile(join(resumablePublication, ".runtime-publish-transaction.json"), "utf8"));
  assert.equal(resumableJournal.version, 1);
  assert.equal(resumableJournal.phase, "rollingBack");
  assert.ok(resumableJournal.entries.some((entry) => entry.rollback === "prepared" && entry.originalDigest !== null));
  await recoverRuntimePublication(resumablePublication, { async syncDirectory() {} });
  await assertGeneration(resumablePublication, "old");
  assert.equal((await readdir(resumablePublication)).some((name) => name.includes(".previous-") || name.startsWith(".runtime-publish-")), false);

  const resumableConflict = join(temporary, "resumable-conflict");
  const resumableConflictStaging = join(temporary, "resumable-conflict-staging");
  await writeGeneration(resumableConflict, "old");
  await writeGeneration(resumableConflictStaging, "new");
  let conflictPublishes = 0;
  let conflictInterrupted = false;
  await assert.rejects(
    publishRuntimeGeneration(resumableConflict, resumableConflictStaging, {
      async renameFile(source, destination) {
        if (source.startsWith(resumableConflictStaging) && destination.startsWith(resumableConflict) && ++conflictPublishes === 3) {
          throw new Error("injected resumable conflict publication failure");
        }
        if (!conflictInterrupted && source.includes(".previous-") && destination.startsWith(resumableConflict)) {
          conflictInterrupted = true;
          await rename(source, destination);
          throw new Error("injected resumable conflict interruption");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /injected resumable conflict interruption/,
  );
  await writeFile(join(resumableConflict, runtimeArtifacts[2]), "external-after-rollback");
  await assert.rejects(
    recoverRuntimePublication(resumableConflict, { async syncDirectory() {} }),
    /runtime publication rollback conflict/,
  );
  assert.equal(await readFile(join(resumableConflict, runtimeArtifacts[2]), "utf8"), "external-after-rollback");
  await access(join(resumableConflict, ".runtime-publish-transaction.json"));

  const backupMovePublication = join(temporary, "backup-move-publication");
  const backupMoveStaging = join(temporary, "backup-move-staging");
  await writeGeneration(backupMovePublication, "old");
  await writeGeneration(backupMoveStaging, "new");
  let backupMoveInterrupted = false;
  await assert.rejects(
    publishRuntimeGeneration(backupMovePublication, backupMoveStaging, {
      async renameFile(source, destination) {
        if (!backupMoveInterrupted && source.startsWith(backupMovePublication) && destination.includes(".previous-")) {
          backupMoveInterrupted = true;
          await rename(source, destination);
          throw new Error("injected backup move interruption");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /injected backup move interruption/,
  );
  await assertGeneration(backupMovePublication, "old");
  assert.equal((await readdir(backupMovePublication)).some((name) => name.includes(".previous-") || name.startsWith(".runtime-publish-")), false);

  const absentOriginal = join(temporary, "absent-original");
  const absentOriginalStaging = join(temporary, "absent-original-staging");
  await writeGeneration(absentOriginal, "old");
  await rm(join(absentOriginal, runtimeArtifacts[2]));
  await writeGeneration(absentOriginalStaging, "new");
  let absentPublishes = 0;
  await assert.rejects(
    publishRuntimeGeneration(absentOriginal, absentOriginalStaging, {
      async renameFile(source, destination) {
        if (source.startsWith(absentOriginalStaging) && destination.startsWith(absentOriginal) && ++absentPublishes === 1) {
          throw new Error("injected absent-original publication failure");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /injected absent-original publication failure/,
  );
  assert.equal(await readFile(join(absentOriginal, runtimeArtifacts[0]), "utf8"), `old:${runtimeArtifacts[0]}`);
  assert.equal(await readFile(join(absentOriginal, runtimeArtifacts[1]), "utf8"), `old:${runtimeArtifacts[1]}`);
  await assert.rejects(access(join(absentOriginal, runtimeArtifacts[2])), { code: "ENOENT" });

  const externalPublication = join(temporary, "external-publication");
  const externalStaging = join(temporary, "external-staging");
  await writeGeneration(externalPublication, "old");
  await writeGeneration(externalStaging, "new");
  let externalPublished = 0;
  await assert.rejects(
    publishRuntimeGeneration(externalPublication, externalStaging, {
      async renameFile(source, destination) {
        if (source.startsWith(externalStaging) && destination.startsWith(externalPublication) && ++externalPublished === 3) {
          await writeFile(join(externalPublication, runtimeArtifacts[0]), "external");
          throw new Error("injected external publication failure");
        }
        await rename(source, destination);
      },
      async syncFile() {},
      async syncDirectory() {},
    }),
    /runtime publication conflict/,
  );
  assert.equal(await readFile(join(externalPublication, runtimeArtifacts[0]), "utf8"), "external");
  assert.equal((await readdir(externalPublication)).some((name) => name.includes(".previous-")), true);
  assert.equal(await exists(join(externalPublication, ".runtime-publish-transaction.json")), true);

  const backupConflict = join(temporary, "backup-conflict");
  const backupConflictId = randomUUID();
  await writeGeneration(backupConflict, "old");
  const backupConflictDestination = join(backupConflict, runtimeArtifacts[0]);
  const backupConflictPrevious = `${backupConflictDestination}.previous-${backupConflictId}`;
  await rename(backupConflictDestination, backupConflictPrevious);
  await writeFile(backupConflictDestination, "external");
  const backupConflictEntries = runtimeArtifacts.map((name, index) => ({
    name,
    digest: "0".repeat(64),
    backupPending: index === 0,
    backedUp: false,
    publishing: false,
    published: false,
  }));
  const backupConflictJournal = join(backupConflict, ".runtime-publish-transaction.json");
  await writeFile(backupConflictJournal, `${JSON.stringify({ version: 1, id: backupConflictId, phase: "publishing", entries: await currentEntries(backupConflict, backupConflictId, backupConflictEntries) })}\n`);
  await assert.rejects(recoverRuntimePublication(backupConflict, { async syncDirectory() {} }), /runtime publication conflict/);
  assert.equal(await readFile(backupConflictDestination, "utf8"), "external", "backup-only recovery overwrote an external runtime artifact");
  await Promise.all([access(backupConflictPrevious), access(backupConflictJournal)]);

  const missingBackup = join(temporary, "missing-backup");
  await writeGeneration(missingBackup, "new");
  const missingBackupId = randomUUID();
  const missingBackupEntries = await Promise.all(runtimeArtifacts.map(async (name, index) => ({
    name,
    digest: index === 0 ? await runtimeArtifactDigest(join(missingBackup, name)) : "0".repeat(64),
    backupPending: false,
    backedUp: index === 0,
    publishing: index === 0,
    published: false,
  })));
  const missingBackupJournal = join(missingBackup, ".runtime-publish-transaction.json");
  await writeFile(missingBackupJournal, `${JSON.stringify({ version: 1, id: missingBackupId, phase: "publishing", entries: await currentEntries(missingBackup, missingBackupId, missingBackupEntries) })}\n`);
  await assert.rejects(recoverRuntimePublication(missingBackup, { async syncDirectory() {} }), /rollback conflict/);
  assert.equal(await readFile(join(missingBackup, runtimeArtifacts[0]), "utf8"), `new:${runtimeArtifacts[0]}`);
  await access(missingBackupJournal);

  const backupRecovery = join(temporary, "backup-recovery");
  const backupRecoveryId = randomUUID();
  await writeGeneration(backupRecovery, "old");
  const backupRecoveryDestination = join(backupRecovery, runtimeArtifacts[0]);
  const backupRecoveryPrevious = `${backupRecoveryDestination}.previous-${backupRecoveryId}`;
  await rename(backupRecoveryDestination, backupRecoveryPrevious);
  const backupRecoveryEntries = runtimeArtifacts.map((name, index) => ({
    name,
    digest: "0".repeat(64),
    backupPending: index === 0,
    backedUp: false,
    publishing: false,
    published: false,
  }));
  await writeFile(join(backupRecovery, ".runtime-publish-transaction.json"), `${JSON.stringify({ version: 1, id: backupRecoveryId, phase: "publishing", entries: await currentEntries(backupRecovery, backupRecoveryId, backupRecoveryEntries) })}\n`);
  await recoverRuntimePublication(backupRecovery, { async syncDirectory() {} });
  assert.equal(await readFile(backupRecoveryDestination, "utf8"), `old:${runtimeArtifacts[0]}`, "backup-only recovery did not restore the old runtime artifact");
  await assert.rejects(access(backupRecoveryPrevious), { code: "ENOENT" });

  const symlinkBackupRecovery = join(temporary, "symlink-backup-recovery");
  const symlinkBackupId = randomUUID();
  const symlinkBackupDestination = join(symlinkBackupRecovery, runtimeArtifacts[0]);
  const symlinkBackupPrevious = `${symlinkBackupDestination}.previous-${symlinkBackupId}`;
  const symlinkBackupTarget = join(symlinkBackupRecovery, "external-target");
  await writeGeneration(symlinkBackupRecovery, "old");
  await writeFile(symlinkBackupTarget, "external");
  await rename(symlinkBackupDestination, symlinkBackupPrevious);
  await rm(symlinkBackupPrevious, { force: true });
  await symlink(symlinkBackupTarget, symlinkBackupPrevious);
  const symlinkBackupEntries = runtimeArtifacts.map((name, index) => ({
    name,
    digest: "0".repeat(64),
    backupPending: index === 0,
    backedUp: false,
    publishing: false,
    published: false,
  }));
  const symlinkBackupJournal = join(symlinkBackupRecovery, ".runtime-publish-transaction.json");
  await writeFile(symlinkBackupJournal, `${JSON.stringify({ version: 1, id: symlinkBackupId, phase: "publishing", entries: await currentEntries(symlinkBackupRecovery, symlinkBackupId, symlinkBackupEntries) })}\n`);
  await assert.rejects(recoverRuntimePublication(symlinkBackupRecovery, { async syncDirectory() {} }), /requires manual recovery/);
  assert.equal((await lstat(symlinkBackupPrevious)).isSymbolicLink(), true, "runtime recovery consumed a symlink backup");
  await assert.rejects(lstat(symlinkBackupDestination), { code: "ENOENT" }, "runtime recovery installed a symlink backup");
  await access(symlinkBackupJournal);

  const crashId = randomUUID();
  const crashEntries = [];
  for (let index = 0; index < 2; index += 1) {
    const name = runtimeArtifacts[index];
    const destination = join(publication, name);
    await rename(destination, `${destination}.previous-${crashId}`);
    await writeFile(destination, `partial:${name}`);
  }
  for (let index = 0; index < runtimeArtifacts.length; index += 1) {
    const name = runtimeArtifacts[index];
    crashEntries.push({
      name,
      digest: await runtimeArtifactDigest(join(publication, name)),
      backupPending: false,
      backedUp: index < 2,
      publishing: false,
      published: index < 2,
    });
  }
  await writeFile(join(publication, ".runtime-publish-transaction.json"), `${JSON.stringify({ version: 1, id: crashId, phase: "publishing", entries: await currentEntries(publication, crashId, crashEntries) })}\n`);
  await recoverRuntimePublication(publication, { async syncDirectory() {} });
  await assertGeneration(publication, "old");

  const committed = join(temporary, "committed");
  const committedStaging = join(temporary, "committed-staging");
  const committedId = randomUUID();
  await writeGeneration(committed, "old");
  await writeGeneration(committedStaging, "new");
  const committedEntries = [];
  for (const name of runtimeArtifacts) {
    const destination = join(committed, name);
    await rename(destination, `${destination}.previous-${committedId}`);
    await rename(join(committedStaging, name), destination);
    committedEntries.push({ name, digest: await runtimeArtifactDigest(destination), backupPending: false, backedUp: true, publishing: false, published: true });
  }
  await writeFile(join(committed, ".runtime-publish-transaction.json"), `${JSON.stringify({ version: 1, id: committedId, phase: "committed", entries: await currentEntries(committed, committedId, committedEntries) })}\n`);
  await rm(join(committed, "ui.js"));
  await recoverRuntimePublication(committed, { async syncDirectory() {} });
  await assertGeneration(committed, "old");

  const malformed = join(temporary, "malformed");
  const sentinel = join(temporary, "sentinel");
  await mkdir(malformed);
  await writeFile(sentinel, "keep");
  await writeFile(join(malformed, ".runtime-publish-transaction.json"), `${JSON.stringify({ version: 1, id: "../../sentinel", phase: "committed", entries: [] })}\n`);
  await assert.rejects(recoverRuntimePublication(malformed, { async syncDirectory() {} }), /requires manual recovery/);
  assert.equal(await readFile(sentinel, "utf8"), "keep");

  const orphan = join(temporary, ".runtime-staging-orphan");
  await mkdir(orphan);
  await writeFile(join(orphan, "partial"), "partial");
  await utimes(orphan, new Date(0), new Date(0));
  const workerPath = join(publication, "worker.js");
  await rename(workerPath, `${workerPath}.previous-${randomUUID()}`);
  await recoverRuntimePublication(publication, { async syncDirectory() {} });
  assert.equal(await readFile(workerPath, "utf8"), "old:worker.js");
  await assert.rejects(access(orphan), { code: "ENOENT" });
  assert.deepEqual((await readdir(publication)).filter((name) => name.includes(".previous-") || name.startsWith(".runtime-publish-")), []);

  const undrained = join(temporary, `.runtime-staging-undrained-${randomUUID()}`);
  await mkdir(undrained);
  await writeFile(join(undrained, ".runtime-undrained.json"), "manual cleanup required\n");
  await utimes(undrained, new Date(0), new Date(0));
  await recoverRuntimePublication(publication, { async syncDirectory() {} });
  await access(undrained);

  const activeStaging = join(temporary, `.runtime-staging-active-${randomUUID()}`);
  const activeOwner = join(activeStaging, ".runtime-staging-owner.json");
  const testScope = "test-scope";
  await mkdir(activeStaging);
  await writeFile(activeOwner, `${JSON.stringify({ pid: 12345, startTime: "active", scope: testScope, token: randomUUID(), createdAt: Date.now() })}\n`);
  const activeCleanupOptions = {
    async syncDirectory() {},
    processIsRunning: (pid) => pid === 12345,
    processStartTime: async (pid) => pid === 12345 ? "active" : null,
    processScope: async () => testScope,
    lockLeaseMs: 1,
  };
  await Promise.all([
    recoverRuntimePublication(publication, activeCleanupOptions),
    recoverRuntimePublication(publication, activeCleanupOptions),
  ]);
  await access(activeStaging);
  await rm(activeStaging, { recursive: true, force: true });

  const freshUnknownStaging = join(temporary, `.runtime-staging-fresh-unknown-${randomUUID()}`);
  const staleUnknownStaging = join(temporary, `.runtime-staging-stale-unknown-${randomUUID()}`);
  for (const staging of [freshUnknownStaging, staleUnknownStaging]) {
    await mkdir(staging);
    await writeFile(join(staging, ".runtime-staging-owner.json"), `${JSON.stringify({ pid: 12345, startTime: null, token: randomUUID(), createdAt: Date.now() })}\n`);
  }
  await utimes(join(staleUnknownStaging, ".runtime-staging-owner.json"), new Date(0), new Date(0));
  const unknownIdentityOptions = {
    async syncDirectory() {},
    processIsRunning: (pid) => pid === 12345,
    processStartTime: async () => null,
    lockLeaseMs: 100,
  };
  await recoverRuntimePublication(publication, unknownIdentityOptions);
  await access(freshUnknownStaging);
  await access(staleUnknownStaging);
  await rm(freshUnknownStaging, { recursive: true, force: true });
  await rm(staleUnknownStaging, { recursive: true, force: true });

  const invisibleFreshStaging = join(temporary, `.runtime-staging-invisible-${randomUUID()}`);
  const invisibleOwner = join(invisibleFreshStaging, ".runtime-staging-owner.json");
  await mkdir(invisibleFreshStaging);
  await writeFile(invisibleOwner, `${JSON.stringify({ pid: 12345, startTime: "other-namespace", scope: "foreign-scope", token: randomUUID(), createdAt: Date.now() })}\n`);
  await recoverRuntimePublication(publication, {
    async syncDirectory() {},
    processIsRunning: () => true,
    processStartTime: async () => "same-numeric-pid-different-process",
    processScope: async () => testScope,
    lockLeaseMs: 100,
  });
  await access(invisibleFreshStaging);
  await rm(invisibleFreshStaging, { recursive: true, force: true });

  const reusedStaging = join(temporary, `.runtime-staging-reused-${randomUUID()}`);
  const reusedOwner = join(reusedStaging, ".runtime-staging-owner.json");
  await mkdir(reusedStaging);
  await writeFile(reusedOwner, `${JSON.stringify({ pid: 12345, startTime: "old-process", scope: testScope, token: randomUUID(), createdAt: Date.now() })}\n`);
  await recoverRuntimePublication(publication, {
    async syncDirectory() {},
    processIsRunning: () => true,
    processStartTime: async () => "new-process",
    processScope: async () => testScope,
    lockLeaseMs: 60_000,
  });
  await assert.rejects(access(reusedStaging), { code: "ENOENT" });

  const preflight = join(temporary, "orphan-preflight");
  await writeGeneration(preflight, "preflight");
  const validBackup = `${join(preflight, runtimeArtifacts[0])}.previous-${randomUUID()}`;
  const invalidLaterBackup = `${join(preflight, runtimeArtifacts[3])}.previous-invalid`;
  await rename(join(preflight, runtimeArtifacts[0]), validBackup);
  await rename(join(preflight, runtimeArtifacts[3]), invalidLaterBackup);
  await assert.rejects(recoverRuntimePublication(preflight, { async syncDirectory() {} }), /requires manual recovery/);
  await access(validBackup);
  await access(invalidLaterBackup);
  await assert.rejects(access(join(preflight, runtimeArtifacts[0])), { code: "ENOENT" });

  const mixed = join(temporary, "orphan-mixed-generations");
  await writeGeneration(mixed, "mixed");
  const firstGeneration = `${join(mixed, runtimeArtifacts[0])}.previous-${randomUUID()}`;
  const secondGeneration = `${join(mixed, runtimeArtifacts[1])}.previous-${randomUUID()}`;
  await rename(join(mixed, runtimeArtifacts[0]), firstGeneration);
  await rename(join(mixed, runtimeArtifacts[1]), secondGeneration);
  await assert.rejects(recoverRuntimePublication(mixed, { async syncDirectory() {} }), /generations require manual recovery/);
  await access(firstGeneration);
  await access(secondGeneration);

  const invalidBackup = `${workerPath}.previous-not-owned`;
  await rename(workerPath, invalidBackup);
  await assert.rejects(recoverRuntimePublication(publication, { async syncDirectory() {} }), /requires manual recovery/);
  assert.ok((await lstat(invalidBackup)).isFile(), "unowned runtime backup was removed");
} finally {
  await rm(temporary, { recursive: true, force: true });
}

console.log("runtime build publication ok");

async function writeGeneration(directory, label) {
  await mkdir(directory, { recursive: true });
  for (const name of runtimeArtifacts) {
    const path = join(directory, name);
    if (name === "wasm") {
      await mkdir(path);
      await writeFile(join(path, "generation"), `${label}:wasm`);
    } else {
      await writeFile(path, `${label}:${name}`);
    }
  }
}

async function assertGeneration(directory, label) {
  for (const name of runtimeArtifacts) {
    const path = name === "wasm" ? join(directory, name, "generation") : join(directory, name);
    assert.equal(await readFile(path, "utf8"), `${label}:${name}`);
  }
}
