import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { access, chmod, link, mkdtemp, mkdir, readFile, readlink, readdir, rename, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { pathToFileURL } from "node:url";

import { acquireGeneratorOutputLock, publishGeneratedFiles, recoverGeneratorTransaction, recoverGeneratorTransactions } from "../../tools/generator-output.mjs";

const exec = promisify(execFile);
const root = resolve(import.meta.dirname, "../..");
const directory = await mkdtemp(join(tmpdir(), "brera-generator-output-"));

try {
  for (const scenario of ["committed-linked", "committed-unlinked", "publishing-linked", "publishing-unlinked"]) {
    for (const concurrent of [false, true]) {
      const transactionDir = join(directory, `changed-restored-${scenario}-${concurrent}`);
      await mkdir(transactionDir);
      const first = join(transactionDir, "first.txt");
      const second = join(transactionDir, "second.txt");
      const firstBackup = `${first}.bak`;
      const secondBackup = `${second}.bak`;
      const journal = join(transactionDir, "transaction.json");
      const digest = value => createHash("sha256").update(value).digest("hex");
      await writeFile(firstBackup, "old first");
      await link(firstBackup, first);
      if (scenario.endsWith("-unlinked")) await rm(firstBackup);
      await writeFile(secondBackup, "old second");
      const entry = (output, backup, original) => ({
        output, backup, temporary: `${output}.tmp`, hadOutput: true, backedUp: true, published: true,
        digest: digest("generated"), originalDigest: digest(original),
      });
      await writeFile(journal, JSON.stringify({
        version: 1,
        phase: scenario.startsWith("publishing-") ? "publishing" : "committed",
        entries: [
          {
            ...entry(first, firstBackup, "old first"),
            ...(scenario.startsWith("publishing-") ? { restorePending: true } : { fallbackRestorePending: true }),
          },
          entry(second, secondBackup, "old second"),
        ],
      }));
      const recovery = recoverGeneratorTransaction(journal, {
        syncFile() {},
        syncDirectory() {},
        async linkFile(source, destination) {
          if (concurrent && source === secondBackup) {
            if (scenario.startsWith("publishing-")) {
              await writeFile(first, "independent edit");
            } else {
              const replacement = join(transactionDir, "replacement");
              await writeFile(replacement, "independent edit");
              await rename(replacement, first);
            }
          }
          await link(source, destination);
        },
      });
      if (concurrent) {
        await assert.rejects(recovery, /restored output changed|backup digest/);
        assert.equal(await readFile(first, "utf8"), "independent edit");
        if (scenario.endsWith("-linked")) {
          assert.equal(await readFile(firstBackup, "utf8"), scenario === "publishing-linked" ? "independent edit" : "old first");
        }
        if (scenario.startsWith("committed-")) assert.equal(await readFile(secondBackup, "utf8"), "old second");
        await access(journal);
      } else {
        await recovery;
        assert.equal(await readFile(first, "utf8"), "old first");
        assert.equal(await readFile(second, "utf8"), "old second");
        await assert.rejects(access(journal), { code: "ENOENT" });
      }
    }
  }

  {
    const transactionDir = join(directory, "restored-cleanup-retry");
    await mkdir(transactionDir);
    const entries = [];
    const digest = value => createHash("sha256").update(value).digest("hex");
    for (const name of ["first", "second"]) {
      const output = join(transactionDir, `${name}.txt`);
      const backup = `${output}.bak`;
      await writeFile(backup, `old ${name}`);
      entries.push({
        output, backup, temporary: `${output}.tmp`, hadOutput: true, backedUp: true, published: true,
        digest: digest(`new ${name}`), originalDigest: digest(`old ${name}`),
      });
    }
    const journal = join(transactionDir, "transaction.json");
    await writeFile(journal, JSON.stringify({ version: 1, phase: "committed", entries }));
    await assert.rejects(recoverGeneratorTransaction(journal, {
      syncFile() {},
      async syncDirectory() {
        if (!await access(entries[0].backup).then(() => true, () => false)) {
          throw new Error("interrupted during cleanup");
        }
      },
    }), /interrupted during cleanup/);
    assert.equal(await readFile(entries[0].output, "utf8"), "old first");
    assert.equal(await readFile(entries[1].output, "utf8"), "old second");
    await assert.rejects(access(entries[0].backup), { code: "ENOENT" });
    await access(entries[1].backup);
    await access(journal);
    await recoverGeneratorTransaction(journal, { syncFile() {}, syncDirectory() {} });
    assert.equal(await readFile(entries[0].output, "utf8"), "old first");
    assert.equal(await readFile(entries[1].output, "utf8"), "old second");
    await assert.rejects(access(entries[1].backup), { code: "ENOENT" });
    await assert.rejects(access(journal), { code: "ENOENT" });
  }

  {
    const transactionDir = join(directory, "restored-cleanup-edit");
    await mkdir(transactionDir);
    const entries = [];
    const digest = value => createHash("sha256").update(value).digest("hex");
    for (const name of ["first", "second"]) {
      const output = join(transactionDir, `${name}.txt`);
      const backup = `${output}.bak`;
      await writeFile(backup, `old ${name}`);
      entries.push({
        output, backup, temporary: `${output}.tmp`, hadOutput: true, backedUp: true, published: true,
        digest: digest(`new ${name}`), originalDigest: digest(`old ${name}`),
      });
    }
    const journal = join(transactionDir, "transaction.json");
    await writeFile(journal, JSON.stringify({ version: 1, phase: "committed", entries }));
    let edited = false;
    await assert.rejects(recoverGeneratorTransaction(journal, {
      syncFile() {},
      async syncDirectory() {
        if (!edited && !await access(entries[0].backup).then(() => true, () => false)) {
          const replacement = join(transactionDir, "replacement");
          await writeFile(replacement, "independent edit");
          await rename(replacement, entries[1].output);
          edited = true;
        }
      },
    }), /manual recovery/);
    assert.equal(edited, true);
    assert.equal(await readFile(entries[0].output, "utf8"), "old first");
    assert.equal(await readFile(entries[1].output, "utf8"), "independent edit");
    assert.equal(await readFile(entries[1].backup, "utf8"), "old second");
    await access(journal);
    const savedEdit = join(transactionDir, "saved-edit");
    await rename(entries[1].output, savedEdit);
    await link(entries[1].backup, entries[1].output);
    await recoverGeneratorTransaction(journal, { syncFile() {}, syncDirectory() {} });
    assert.equal(await readFile(entries[0].output, "utf8"), "old first");
    assert.equal(await readFile(entries[1].output, "utf8"), "old second");
    assert.equal(await readFile(savedEdit, "utf8"), "independent edit");
    await assert.rejects(access(journal), { code: "ENOENT" });
  }

  for (const phase of ["publishing", "publishing-remove", "committed"]) {
    for (const concurrent of [false, true]) {
      const transactionDir = join(directory, `restore-race-${phase}-${concurrent}`);
      await mkdir(transactionDir);
      const output = join(transactionDir, "output.txt");
      const backup = `${output}.bak`;
      const journal = join(transactionDir, "transaction.json");
      await writeFile(backup, "original");
      await writeFile(journal, JSON.stringify({
        version: 1,
        phase: phase === "publishing-remove" ? "publishing" : phase,
        entries: [{
          output, backup, temporary: phase === "publishing-remove" ? null : `${output}.tmp`,
          hadOutput: true, backedUp: true, published: true, remove: phase === "publishing-remove",
          digest: createHash("sha256").update("generated").digest("hex"),
          originalDigest: createHash("sha256").update("original").digest("hex"),
        }],
      }));
      const recovery = recoverGeneratorTransaction(journal, {
        syncFile() {},
        syncDirectory() {},
        async linkFile(source, destination) {
          if (concurrent && source === backup) await writeFile(output, "competing edit");
          return link(source, destination);
        },
      });
      if (concurrent) {
        await assert.rejects(recovery, /conflict/);
        assert.equal(await readFile(output, "utf8"), "competing edit");
        assert.equal(await readFile(backup, "utf8"), "original");
        await access(journal);
        await rename(output, join(transactionDir, "competing.txt"));
        await recoverGeneratorTransaction(journal, { syncFile() {}, syncDirectory() {} });
        assert.equal(await readFile(join(transactionDir, "competing.txt"), "utf8"), "competing edit");
      } else {
        await recovery;
      }
      assert.equal(await readFile(output, "utf8"), "original");
      await assert.rejects(access(backup), { code: "ENOENT" });
      await assert.rejects(access(journal), { code: "ENOENT" });
    }
  }

  for (const phase of ["publishing", "committed"]) {
    for (const interruption of ["after-link", "after-backup-removal"]) {
      const transactionDir = join(directory, `restore-retry-${phase}-${interruption}`);
      await mkdir(transactionDir);
      const output = join(transactionDir, "output.txt");
      const backup = `${output}.bak`;
      const journal = join(transactionDir, "transaction.json");
      await writeFile(backup, "original");
      await writeFile(journal, JSON.stringify({
        version: 1, phase,
        entries: [{
          output, backup, temporary: `${output}.tmp`, hadOutput: true, backedUp: true, published: true,
          digest: createHash("sha256").update("generated").digest("hex"),
          originalDigest: createHash("sha256").update("original").digest("hex"),
        }],
      }));
      let linked = false;
      await assert.rejects(recoverGeneratorTransaction(journal, {
        syncFile() {},
        async syncDirectory() {
          if (linked && interruption === "after-backup-removal"
            && !await access(backup).then(() => true, () => false)) throw new Error("interrupted after backup removal");
        },
        async linkFile(source, destination) {
          await link(source, destination);
          if (source === backup) {
            linked = true;
            if (interruption === "after-link") throw new Error("interrupted after link");
          }
        },
      }), /interrupted/);
      assert.equal(await readFile(output, "utf8"), "original");
      await access(journal);
      await recoverGeneratorTransaction(journal, { syncFile() {}, syncDirectory() {} });
      assert.equal(await readFile(output, "utf8"), "original");
      await assert.rejects(access(backup), { code: "ENOENT" });
      await assert.rejects(access(journal), { code: "ENOENT" });
    }
  }

  {
    const transactionDir = join(directory, "restore-changed-after-plan");
    await mkdir(transactionDir);
    const entries = [];
    for (const name of ["first", "second"]) {
      const output = join(transactionDir, `${name}.txt`);
      const backup = `${output}.bak`;
      const temporary = `${output}.tmp`;
      await writeFile(output, `generated ${name}`);
      await link(output, temporary);
      await writeFile(backup, `original ${name}`);
      entries.push({
        output, backup, temporary, hadOutput: true, backedUp: true, published: true,
        digest: createHash("sha256").update(`generated ${name}`).digest("hex"),
        originalDigest: createHash("sha256").update(`original ${name}`).digest("hex"),
      });
    }
    const journal = join(transactionDir, "transaction.json");
    await writeFile(journal, JSON.stringify({ version: 1, phase: "publishing", entries }));
    let edited = false;
    await assert.rejects(recoverGeneratorTransaction(journal, {
      syncFile() {},
      async syncDirectory() {
        if (!edited) {
          await writeFile(entries[0].output, "competing edit");
          edited = true;
        }
      },
    }), /conflict/);
    assert.equal(await readFile(entries[0].output, "utf8"), "competing edit");
    assert.equal(await readFile(entries[0].backup, "utf8"), "original first");
    await access(journal);
  }

  for (const interfere of [false, true]) {
    const transactionDir = join(directory, `edited-backup-${interfere}`);
    await mkdir(transactionDir);
    const output = join(transactionDir, "output.txt");
    const retained = join(transactionDir, "later-edit.txt");
    await writeFile(output, "original");
    let edited = false;
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "generated" }], {
      transactionDir,
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (source === output && !edited) {
          await writeFile(output, "concurrent edit");
          edited = true;
        }
        await rename(source, destination);
      },
      async linkFile(source, destination) {
        if (interfere && source.endsWith(".bak") && destination === output) await writeFile(output, "later edit");
        await link(source, destination);
      },
    }), /generated output/);
    assert.equal(edited, true);
    if (interfere) {
      assert.equal(await readFile(output, "utf8"), "later edit");
      await rename(output, retained);
      await recoverGeneratorTransactions(transactionDir, { syncDirectory() {} });
      assert.equal(await readFile(retained, "utf8"), "later edit");
    }
    assert.equal(await readFile(output, "utf8"), "concurrent edit");
    assert.deepEqual((await readdir(transactionDir)).filter(name => name.includes(".brera-generator-transaction-")), []);
  }

  {
    const transactionDir = join(directory, "edited-after-backup");
    await mkdir(transactionDir);
    const output = join(transactionDir, "output.txt");
    await writeFile(output, "original");
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "generated" }], {
      transactionDir,
      syncFile() {},
      syncDirectory() {},
      async linkFile(source, destination) {
        await link(source, destination);
        if (destination === output && source.endsWith(".tmp")) {
          const backup = (await readdir(transactionDir)).find(name => name.endsWith(".bak"));
          assert.ok(backup);
          await writeFile(join(transactionDir, backup), "late edit");
        }
      },
    }), /generated output changed/);
    assert.equal(await readFile(output, "utf8"), "late edit");
    assert.deepEqual((await readdir(transactionDir)).filter(name => name.includes(".brera-generator-transaction-")), []);
  }

  {
    const transactionDir = join(directory, "edited-before-removal");
    await mkdir(transactionDir);
    const output = join(transactionDir, "obsolete.txt");
    await writeFile(output, "original");
    await assert.rejects(publishGeneratedFiles([], {
      transactionDir,
      removePaths: [output],
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (source === output) await writeFile(output, "concurrent edit");
        await rename(source, destination);
      },
    }), /generated output changed/);
    assert.equal(await readFile(output, "utf8"), "concurrent edit");
  }

  for (const interrupted of ["after-link", "after-backup-removal", "after-plan-edit"]) {
    const transactionDir = join(directory, `concurrent-recovery-${interrupted}`);
    await mkdir(transactionDir);
    const digest = value => createHash("sha256").update(value).digest("hex");
    const entries = [];
    for (const name of ["changed", "other"]) {
      const output = join(transactionDir, `${name}.txt`);
      const backup = `${output}.bak`;
      const temporary = `${output}.tmp`;
      await writeFile(output, `generated ${name}`);
      await link(output, temporary);
      await writeFile(backup, name === "changed" ? "concurrent edit" : "original other");
      entries.push({
        output, backup, temporary, hadOutput: true, backedUp: true, published: true,
        digest: digest(`generated ${name}`),
        originalDigest: digest(name === "changed" ? "concurrent edit" : "original other"),
        ...(name === "changed" ? { concurrentEdit: true } : {}),
      });
    }
    const journal = join(transactionDir, ".brera-generator-transaction-00000000-0000-4000-8000-000000000010.json");
    await writeFile(journal, JSON.stringify({ version: 1, phase: "publishing", entries }));
    let linked = false;
    let edited = false;
    await assert.rejects(recoverGeneratorTransaction(journal, {
      async linkFile(source, destination) {
        await link(source, destination);
        if (source === entries[0].backup) {
          linked = true;
          if (interrupted === "after-link") throw new Error("interrupted after link");
        }
      },
      async syncDirectory() {
        if (interrupted === "after-plan-edit" && !edited) {
          await writeFile(entries[0].output, "later edit");
          edited = true;
        }
        if (linked && interrupted === "after-backup-removal"
          && !await access(entries[0].backup).then(() => true, () => false)) throw new Error("interrupted after backup removal");
      },
    }), /interrupted|concurrent edit/);
    if (interrupted === "after-plan-edit") {
      assert.equal(await readFile(entries[0].output, "utf8"), "later edit");
      assert.equal(await readFile(entries[0].backup, "utf8"), "concurrent edit");
      assert.equal(await readFile(entries[1].output, "utf8"), "original other");
      await access(journal);
      continue;
    }
    assert.equal(await readFile(entries[0].output, "utf8"), "concurrent edit");
    assert.equal(await readFile(entries[1].output, "utf8"), "original other");
    await recoverGeneratorTransaction(journal, { syncDirectory() {} });
    assert.equal(await readFile(entries[0].output, "utf8"), "concurrent edit");
    assert.equal(await readFile(entries[1].output, "utf8"), "original other");
    await assert.rejects(access(journal), { code: "ENOENT" });
  }

  {
    const transactionDir = join(directory, "edit-after-commit");
    await mkdir(transactionDir);
    const output = join(transactionDir, "output.txt");
    await writeFile(output, "original");
    let editedBackup;
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "generated" }], {
      transactionDir,
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (destination.endsWith(".json")) {
          const state = JSON.parse(await readFile(source, "utf8"));
          if (state.phase === "committed") {
            await rename(source, destination);
            editedBackup = state.entries[0].backup;
            await writeFile(editedBackup, "late edit");
            return;
          }
        }
        await rename(source, destination);
      },
    }), /rollback failed/);
    assert.equal(await readFile(output, "utf8"), "generated");
    assert.equal(await readFile(editedBackup, "utf8"), "late edit");
    assert.ok((await readdir(transactionDir)).some(name => name.endsWith(".json")));
  }

  for (const boundary of ["journal", "link", "same-content", "existing-link", "existing-same-content"]) {
    const transactionDir = join(directory, `concurrent-${boundary}`);
    await mkdir(transactionDir);
    const output = join(transactionDir, "output.txt");
    const competing = boundary.includes("same-content") ? "generated" : "concurrent";
    if (boundary.startsWith("existing")) await writeFile(output, "previous");
    let inserted = false;
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "generated" }], {
      transactionDir,
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (boundary === "journal" && !inserted && destination.endsWith(".json")) {
          const state = JSON.parse(await readFile(source, "utf8"));
          if (state.phase === "publishing") {
            await rename(source, destination);
            await writeFile(output, competing);
            inserted = true;
            return;
          }
        }
        return rename(source, destination);
      },
      async linkFile(source, destination) {
        if (boundary !== "journal" && destination === output) {
          await writeFile(output, competing);
          inserted = true;
        }
        return link(source, destination);
      },
    }));
    assert.equal(inserted, true);
    assert.equal(await readFile(output, "utf8"), competing);
  }

  const first = join(directory, "first.txt");
  const second = join(directory, "second.txt");
  await Promise.all([writeFile(first, "old first"), writeFile(second, "old second")]);
  await assert.rejects(
    publishGeneratedFiles(
      [{ path: first, content: "new first" }, { path: second, content: "new second" }],
      {
        transactionDir: directory,
        syncFile() {},
        syncDirectory() {},
        async linkFile(source, destination) {
          if (destination === second && !source.endsWith(".bak")) throw new Error("injected publication failure");
          return link(source, destination);
        },
      },
    ),
    /injected publication failure/,
  );
  assert.equal(await readFile(first, "utf8"), "old first");
  assert.equal(await readFile(second, "utf8"), "old second");
  assert.deepEqual((await readdir(directory)).filter((name) => name.includes(".brera-generator-transaction-")), []);

  for (const identical of [false, true]) {
    const output = join(directory, `untouched-${identical}.txt`);
    await writeFile(output, "original");
    await assert.rejects(publishGeneratedFiles([{ path: output, content: identical ? "original" : "replacement" }], {
      transactionDir: directory,
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (source === output) throw new Error("injected backup failure");
        await rename(source, destination);
      },
    }), /injected backup failure/);
    assert.equal(await readFile(output, "utf8"), "original");
    assert.deepEqual((await readdir(directory)).filter((name) => name.includes(".brera-generator-transaction-")), []);
  }

  for (const interrupted of ["first", "second", "removed"]) {
    const transactionDir = join(directory, `rollback-${interrupted}`);
    await mkdir(transactionDir);
    const outputs = Object.fromEntries(["first", "second", "removed"].map((name) => [name, join(transactionDir, `${name}.txt`)]));
    await Promise.all(Object.entries(outputs).map(([name, output]) => writeFile(output, `old ${name}`)));
    await assert.rejects(publishGeneratedFiles([
      { path: outputs.first, content: "new first" },
      { path: outputs.second, content: "new second" },
    ], {
      transactionDir,
      removePaths: [outputs.removed],
      syncFile() {},
      syncDirectory() {},
      async linkFile(source, destination) {
        if (destination === outputs.second && !source.endsWith(".bak")) throw new Error("injected publication failure");
        await link(source, destination);
        if (destination === outputs[interrupted] && source.endsWith(".bak")) throw new Error("interrupted after restore");
      },
    }), (error) => error instanceof AggregateError && error.errors[1].message === "interrupted after restore");
    assert.equal(await readFile(outputs[interrupted], "utf8"), `old ${interrupted}`);
    await recoverGeneratorTransactions(transactionDir, { syncDirectory() {} });
    for (const [name, output] of Object.entries(outputs)) assert.equal(await readFile(output, "utf8"), `old ${name}`);
    assert.deepEqual((await readdir(transactionDir)).filter((name) => name.includes(".brera-generator-transaction-")), []);
    await publishGeneratedFiles([{ path: outputs.first, content: "next generation" }], { transactionDir, syncFile() {}, syncDirectory() {} });
    assert.equal(await readFile(outputs.first, "utf8"), "next generation");
  }

  const orphanOutput = join(directory, "orphan.txt");
  const orphanTemp = `${orphanOutput}.brera-generator-transaction-00000000-0000-4000-8000-000000000000.tmp`;
  const orphanJournal = join(directory, ".brera-generator-transaction-00000000-0000-4000-8000-000000000000.json");
  const orphanJournalTemp = `${orphanJournal}.11111111-1111-4111-8111-111111111111.tmp`;
  await writeFile(orphanTemp, "orphan");
  await writeFile(orphanJournalTemp, "orphan journal temp");
  await writeFile(orphanJournal, `${JSON.stringify({
    version: 1,
    id: "00000000-0000-4000-8000-000000000000",
    phase: "preparing",
    entries: [{ output: orphanOutput, temporary: orphanTemp, backup: `${orphanOutput}.bak`, sourcePath: null, digest: "0".repeat(64), hadOutput: false, backedUp: false, published: false }],
  })}\n`);
  await publishGeneratedFiles([{ path: join(directory, "orphan-recovery.txt"), content: "recovered orphan" }], { transactionDir: directory, syncFile() {}, syncDirectory() {} });
  await assert.rejects(readFile(orphanTemp), { code: "ENOENT" });
  await assert.rejects(readFile(orphanJournalTemp), { code: "ENOENT" });
  await assert.rejects(readFile(orphanJournal), { code: "ENOENT" });

  const sourcePath = join(directory, ".brera-generator-source-00000000-0000-4000-8000-000000000001.tmp");
  const sourceOutput = join(directory, "source-output.txt");
  await writeFile(sourcePath, "pre-staged source");
  await publishGeneratedFiles([{ path: sourceOutput, sourcePath }], { transactionDir: directory, syncFile() {}, syncDirectory() {} });
  assert.equal(await readFile(sourceOutput, "utf8"), "pre-staged source");
  assert.equal(await readFile(sourcePath, "utf8"), "pre-staged source");

  const sourceFailure = join(directory, "source-failure.txt");
  const sourceFailureOutput = join(directory, "source-failure-output.txt");
  await writeFile(sourceFailure, "source failure");
  await assert.rejects(
    publishGeneratedFiles([{ path: sourceFailureOutput, sourcePath: sourceFailure }], {
      transactionDir: directory,
      copyFile() {
        const error = new Error("injected cross-device copy failure");
        error.code = "EXDEV";
        throw error;
      },
      syncFile() {},
      syncDirectory() {},
    }),
    (error) => error.code === "EXDEV",
  );
  assert.equal(await readFile(sourceFailure, "utf8"), "source failure");
  await assert.rejects(readFile(sourceFailureOutput), { code: "ENOENT" });

  const sourceSyncFailure = join(directory, "source-sync-failure.txt");
  const sourceSyncFailureOutput = join(directory, "source-sync-failure-output.txt");
  await writeFile(sourceSyncFailure, "source sync failure");
  let sourceSyncCount = 0;
  await assert.rejects(
    publishGeneratedFiles([{ path: sourceSyncFailureOutput, sourcePath: sourceSyncFailure }], {
      transactionDir: directory,
      syncDirectory() {},
      syncFile() {
        sourceSyncCount += 1;
        if (sourceSyncCount === 2) throw new Error("injected source temp sync failure");
      },
    }),
    /injected source temp sync failure/,
  );
  assert.equal(await readFile(sourceSyncFailure, "utf8"), "source sync failure");
  await assert.rejects(readFile(sourceSyncFailureOutput), { code: "ENOENT" });

  const sourcePublishFailure = join(directory, "source-publish-failure.txt");
  const sourcePublishOutput = join(directory, "source-publish-output.txt");
  await writeFile(sourcePublishFailure, "source publish failure");
  await writeFile(sourcePublishOutput, "old output");
  await assert.rejects(
    publishGeneratedFiles([{ path: sourcePublishOutput, sourcePath: sourcePublishFailure }], {
      transactionDir: directory,
      syncFile() {},
      syncDirectory() {},
      async linkFile(source, destination) {
        if (destination === sourcePublishOutput && !source.endsWith(".bak")) throw new Error("injected source publication failure");
        return link(source, destination);
      },
    }),
    /injected source publication failure/,
  );
  assert.equal(await readFile(sourcePublishFailure, "utf8"), "source publish failure");
  assert.equal(await readFile(sourcePublishOutput, "utf8"), "old output");

  const removeFailureOutput = join(directory, "remove-failure-output.txt");
  const removeFailurePack = join(directory, "remove-failure-pack.bin");
  await writeFile(removeFailureOutput, "old output");
  await writeFile(removeFailurePack, "old pack");
  await assert.rejects(
    publishGeneratedFiles([{ path: removeFailureOutput, content: "new output" }], {
      removePaths: [removeFailurePack],
      transactionDir: directory,
      syncFile() {},
      syncDirectory() {},
      async linkFile(source, destination) {
        if (destination === removeFailureOutput && !source.endsWith(".bak")) throw new Error("injected delete rollback failure");
        return link(source, destination);
      },
    }),
    /injected delete rollback failure/,
  );
  assert.equal(await readFile(removeFailureOutput, "utf8"), "old output");
  assert.equal(await readFile(removeFailurePack, "utf8"), "old pack");

  const removeRenameFailureOutput = join(directory, "remove-rename-failure-output.txt");
  const removeRenameFailurePack = join(directory, "remove-rename-failure-pack.bin");
  await writeFile(removeRenameFailureOutput, "old output");
  await writeFile(removeRenameFailurePack, "old pack");
  await assert.rejects(
    publishGeneratedFiles([{ path: removeRenameFailureOutput, content: "new output" }], {
      removePaths: [removeRenameFailurePack],
      transactionDir: directory,
      syncFile() {},
      syncDirectory() {},
      async renameFile(source, destination) {
        if (destination.startsWith(`${removeRenameFailurePack}.`) && destination.endsWith(".bak")) {
          throw new Error("injected delete backup failure");
        }
        return rename(source, destination);
      },
    }),
    /injected delete backup failure/,
  );
  assert.equal(await readFile(removeRenameFailureOutput, "utf8"), "old output");
  assert.equal(await readFile(removeRenameFailurePack, "utf8"), "old pack");

  await assert.rejects(
    publishGeneratedFiles([{ path: join(directory, ".brera-generator-output.lock"), content: "reserved" }], { transactionDir: directory }),
    /reserved publisher namespace/,
  );
  await assert.rejects(
    publishGeneratedFiles([{ path: join(directory, ".brera-generator-output.lock.guard"), content: "reserved" }], { transactionDir: directory }),
    /reserved publisher namespace/,
  );

  for (const existing of [false, true]) {
    const output = join(directory, existing ? "checkpoint-existing.txt" : "checkpoint-new.txt");
    if (existing) await writeFile(output, "checkpoint old");
    let syncCount = 0;
    await assert.rejects(
      publishGeneratedFiles([{ path: output, content: "checkpoint new" }], {
        transactionDir: directory,
        syncDirectory() {},
        async syncFile() {
          syncCount += 1;
          if (syncCount === 4) throw new Error("injected checkpoint sync failure");
        },
      }),
      /injected checkpoint sync failure/,
    );
    if (existing) assert.equal(await readFile(output, "utf8"), "checkpoint old");
    else await assert.rejects(readFile(output), { code: "ENOENT" });
  }

  const parallelA = join(directory, "parallel-a.txt");
  const parallelB = join(directory, "parallel-b.txt");
  await Promise.all([writeFile(parallelA, "parallel old a"), writeFile(parallelB, "parallel old b")]);
  const parallelOptions = { transactionDir: directory, syncFile: async () => {}, syncDirectory: async () => {} };
  const parallelResults = await Promise.allSettled([
    publishGeneratedFiles([{ path: parallelA, content: "parallel a1" }, { path: parallelB, content: "parallel b1" }], parallelOptions),
    publishGeneratedFiles([{ path: parallelA, content: "parallel a2" }, { path: parallelB, content: "parallel b2" }], parallelOptions),
  ]);
  assert.deepEqual(parallelResults.map(({ status }) => status), ["fulfilled", "fulfilled"]);
  const parallelValues = [await readFile(parallelA, "utf8"), await readFile(parallelB, "utf8")];
  assert.ok(
    (parallelValues[0] === "parallel a1" && parallelValues[1] === "parallel b1")
      || (parallelValues[0] === "parallel a2" && parallelValues[1] === "parallel b2"),
    `concurrent generation mixed output generations: ${parallelValues.join(", ")}`,
  );

  {
    const project = join(directory, "shared-output");
    const transactionDir = join(project, ".brera-generator");
    const output = join(project, ".brera-project.json");
    const pack = join(project, ".brera-project.msgpack");
    await mkdir(project);
    await Promise.all([writeFile(output, "old index"), writeFile(pack, "old pack")]);
    const controller = new AbortController();
    const options = { transactionDir, relativeJournalPaths: true, syncFile() {}, syncDirectory() {} };
    await assert.rejects(publishGeneratedFiles([
      { path: output, content: "new index" },
      { path: pack, content: "new pack" },
    ], {
      ...options,
      signal: controller.signal,
      async renameFile(source, destination) {
        await rename(source, destination);
        if (source === output) controller.abort(new Error("cancelled publication"));
      },
    }), /cancelled publication/);
    assert.equal(await readFile(output, "utf8"), "old index");
    assert.equal(await readFile(pack, "utf8"), "old pack");
    assert.deepEqual((await readdir(transactionDir)).filter((name) => name.endsWith(".json")), []);

    let releaseBackup;
    const hold = new Promise((resolve) => { releaseBackup = resolve; });
    let notifyBackup;
    const backedUp = new Promise((resolve) => { notifyBackup = resolve; });
    const firstPublish = publishGeneratedFiles([
      { path: output, content: "first index" },
      { path: pack, content: "first pack" },
    ], {
      ...options,
      async renameFile(source, destination) {
        await rename(source, destination);
        if (source === output) {
          notifyBackup();
          await hold;
        }
      },
    });
    await backedUp;
    const journalName = (await readdir(transactionDir)).find((name) => name.endsWith(".json"));
    const journal = await readFile(join(transactionDir, journalName), "utf8");
    assert.equal(journal.includes(project), false);
    assert.equal(JSON.parse(journal).version, 2);
    const secondPublish = publishGeneratedFiles([
      { path: output, content: "second index" },
      { path: pack, content: "second pack" },
    ], options);
    releaseBackup();
    await Promise.all([firstPublish, secondPublish]);
    assert.equal(await readFile(output, "utf8"), "second index");
    assert.equal(await readFile(pack, "utf8"), "second pack");

    const unknown = `${output}..brera-generator-transaction-00000000-0000-4000-8000-000000000001.bak`;
    await writeFile(unknown, "prior backup");
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "replacement" }], options), /original generator workspace/);
    assert.equal(await readFile(unknown, "utf8"), "prior backup");
    assert.equal(await readFile(output, "utf8"), "second index");
    await rm(unknown);

    const legacyDir = join(directory, "legacy-journals");
    await mkdir(legacyDir);
    const id = "00000000-0000-4000-8000-000000000002";
    const temporary = `${output}..brera-generator-transaction-${id}.tmp`;
    const backup = `${output}..brera-generator-transaction-${id}.bak`;
    const legacy = join(legacyDir, `.brera-generator-transaction-${id}.json`);
    const unrelated = join(legacyDir, ".brera-generator-transaction-00000000-0000-4000-8000-000000000003.json");
    await writeFile(temporary, "interrupted staging");
    await writeFile(legacy, JSON.stringify({
      version: 1, id, phase: "preparing",
      entries: [{ output, temporary, backup, hadOutput: false, backedUp: false }],
    }));
    await writeFile(unrelated, JSON.stringify({
      version: 1, phase: "preparing", entries: [{ output: join(directory, "unrelated.txt") }],
    }));
    await publishGeneratedFiles([{ path: output, content: "after legacy recovery" }], { ...options, legacyTransactionDir: legacyDir });
    await assert.rejects(access(legacy), { code: "ENOENT" });
    await assert.rejects(access(temporary), { code: "ENOENT" });
    await access(unrelated);
    assert.equal(await readFile(output, "utf8"), "after legacy recovery");

    if (process.platform !== "win32" && process.getuid?.() !== 0) {
      const inaccessible = join(directory, "inaccessible-legacy");
      await mkdir(join(inaccessible, "nested"), { recursive: true });
      const inaccessibleJournal = join(legacyDir, ".brera-generator-transaction-00000000-0000-4000-8000-000000000004.json");
      await writeFile(inaccessibleJournal, JSON.stringify({ version: 1, phase: "preparing", entries: [{ output: join(inaccessible, "nested", "other.json") }] }));
      await chmod(inaccessible, 0);
      try {
        await publishGeneratedFiles([{ path: output, content: "after inaccessible journal" }], { ...options, legacyTransactionDir: legacyDir });
        assert.equal(await readFile(output, "utf8"), "after inaccessible journal");
        await access(inaccessibleJournal);
        const mixedInaccessible = join(legacyDir, ".brera-generator-transaction-00000000-0000-4000-8000-000000000005.json");
        await writeFile(mixedInaccessible, JSON.stringify({ version: 1, phase: "preparing", entries: [{ output }, { output: join(inaccessible, "nested", "other.json") }] }));
        await assert.rejects(publishGeneratedFiles([{ path: output, content: "bad" }], { ...options, legacyTransactionDir: legacyDir }), /unrelated outputs/);
        assert.equal(await readFile(output, "utf8"), "after inaccessible journal");
        await rm(mixedInaccessible);
      } finally {
        await chmod(inaccessible, 0o700);
      }
      await rm(inaccessibleJournal);
      await writeFile(output, "after legacy recovery");
    }

    const mixed = join(legacyDir, `.brera-generator-transaction-${id}.json`);
    const outside = join(directory, "legacy-unrelated-output");
    await writeFile(outside, "keep");
    await writeFile(mixed, JSON.stringify({
      version: 1, id, phase: "preparing",
      entries: [
        { output, temporary, backup, hadOutput: false, backedUp: false },
        { output: outside, temporary: outside, backup: outside, hadOutput: false, backedUp: false },
      ],
    }));
    await assert.rejects(publishGeneratedFiles([{ path: output, content: "replacement" }], { ...options, legacyTransactionDir: legacyDir }), /unrelated outputs/);
    assert.equal(await readFile(outside, "utf8"), "keep");
    await rm(mixed);

    const sharedJournal = join(transactionDir, `.brera-generator-transaction-${id}.json`);
    const entry = {
      output: ".brera-project.json", remove: false,
      temporary: `.brera-project.json..brera-generator-transaction-${id}.tmp`,
      backup: `.brera-project.json..brera-generator-transaction-${id}.bak`,
      hadOutput: false, backedUp: false, published: false,
    };
    for (const state of [
      { version: 1, id, phase: "preparing", entries: [{ ...entry, output: outside, temporary: outside, backup: outside }] },
      { version: 2, id, phase: "preparing", entries: [{ ...entry, output: "legacy-unrelated-output", temporary: `legacy-unrelated-output..brera-generator-transaction-${id}.tmp`, backup: `legacy-unrelated-output..brera-generator-transaction-${id}.bak` }] },
      { version: 2, id: "00000000-0000-4000-8000-000000000003", phase: "preparing", entries: [entry] },
    ]) {
      await writeFile(sharedJournal, JSON.stringify(state));
      await assert.rejects(publishGeneratedFiles([{ path: output, content: "replacement" }], options), /invalid generator transaction/);
      assert.equal(await readFile(outside, "utf8"), "keep");
      assert.equal(await readFile(output, "utf8"), "after legacy recovery");
      await rm(sharedJournal);
    }
    if (process.platform !== "win32") {
      await symlink(outside, sharedJournal);
      await assert.rejects(publishGeneratedFiles([{ path: output, content: "replacement" }], options), /invalid generator transaction/);
      assert.equal(await readFile(outside, "utf8"), "keep");
      await rm(sharedJournal);
      const symlinkDir = join(directory, "linked-output");
      await mkdir(symlinkDir);
      await symlink(transactionDir, join(symlinkDir, ".brera-generator"));
      await assert.rejects(publishGeneratedFiles([{ path: join(symlinkDir, "output"), content: "replacement" }], {
        ...options, transactionDir: join(symlinkDir, ".brera-generator"),
      }), /invalid generator transaction directory/);
    }
  }

  const lockPath = join(directory, ".brera-generator-output.lock");
  const childScript = `import { acquireGeneratorOutputLock } from ${JSON.stringify(pathToFileURL(join(root, "tools/generator-output.mjs")).href)}; await acquireGeneratorOutputLock(${JSON.stringify(directory)}); console.log("locked"); setInterval(() => {}, 1000);`;
  const child = spawn(process.execPath, ["--input-type=module", "-e", childScript], { cwd: directory, stdio: ["ignore", "pipe", "inherit"] });
  for (let index = 0; index < 100; index += 1) {
    try {
      await access(lockPath);
      break;
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    if (index === 99) throw new Error("generator lock child did not acquire lock");
  }
  child.kill("SIGKILL");
  await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", resolve);
  });
  await publishGeneratedFiles([{ path: join(directory, "after-crash.txt"), content: "recovered" }], parallelOptions);
  assert.equal(await readFile(join(directory, "after-crash.txt"), "utf8"), "recovered");

  const permanentDir = join(directory, "permanent-guard");
  await mkdir(permanentDir);
  const permanentPath = join(permanentDir, ".brera-generator-output.lock");
  const permanentRelease = await acquireGeneratorOutputLock(permanentDir);
  await permanentRelease();
  await access(`${permanentPath}.guard`);
  await assert.rejects(access(permanentPath), { code: "ENOENT" }, "released guard metadata was not removed");

  const invalidOwnerDir = join(directory, "invalid-owner");
  await mkdir(invalidOwnerDir);
  const invalidOwnerPath = join(invalidOwnerDir, ".brera-generator-output.lock");
  const invalidOwner = `${JSON.stringify({ pid: process.pid, token: "incomplete", createdAt: Date.now() })}\n`;
  await writeFile(invalidOwnerPath, invalidOwner);
  await assert.rejects(acquireGeneratorOutputLock(invalidOwnerDir), /build lock metadata requires manual recovery/);
  assert.equal(await readFile(invalidOwnerPath, "utf8"), invalidOwner);
  await rm(invalidOwnerPath);
  await (await acquireGeneratorOutputLock(invalidOwnerDir))();

  const missingBackupOutput = join(directory, "missing-backup.txt");
  await writeFile(missingBackupOutput, "new output");
  const missingBackupJournal = join(directory, ".brera-generator-transaction-missing-backup.json");
  await writeFile(missingBackupJournal, `${JSON.stringify({
    version: 1,
    phase: "publishing",
    entries: [{ output: missingBackupOutput, temporary: `${missingBackupOutput}.tmp`, backup: `${missingBackupOutput}.bak`, digest: createHash("sha256").update("new output").digest("hex"), hadOutput: true, backedUp: true, published: true }],
  })}\n`);
  await assert.rejects(recoverGeneratorTransaction(missingBackupJournal, { syncDirectory() {} }), /manual recovery/);
  assert.equal(await readFile(missingBackupOutput, "utf8"), "new output");

  for (const published of [false, true]) {
    const output = join(directory, `changed-original-${published}.txt`);
    const journal = `${output}.json`;
    await writeFile(output, "new output");
    await writeFile(journal, JSON.stringify({
      version: 1,
      phase: "publishing",
      entries: [{
        output,
        temporary: `${output}.tmp`,
        backup: `${output}.bak`,
        digest: createHash("sha256").update("new output").digest("hex"),
        originalDigest: createHash("sha256").update("old output").digest("hex"),
        hadOutput: true,
        backedUp: published,
        published,
      }],
    }));
    await assert.rejects(recoverGeneratorTransaction(journal, { syncDirectory() {} }), /manual recovery/);
    assert.equal(await readFile(output, "utf8"), "new output");
    await access(journal);
  }

  const digestRecoveryOutput = join(directory, "digest-recovery.txt");
  const digestRecoveryBackup = `${digestRecoveryOutput}.brera-generator-transaction-digest.bak`;
  const digestRecoveryJournal = join(directory, ".brera-generator-transaction-digest.json");
  await writeFile(digestRecoveryOutput, "new output");
  await writeFile(digestRecoveryBackup, "old output");
  await writeFile(digestRecoveryJournal, `${JSON.stringify({
    version: 1,
    phase: "publishing",
    entries: [{
      output: digestRecoveryOutput,
      temporary: `${digestRecoveryOutput}.tmp`,
      backup: digestRecoveryBackup,
      digest: createHash("sha256").update("new output").digest("hex"),
      originalDigest: createHash("sha256").update("old output").digest("hex"),
      hadOutput: true,
      backedUp: true,
      published: true,
    }],
  })}\n`);
  await writeFile(digestRecoveryBackup, "corrupted backup");
  await assert.rejects(recoverGeneratorTransaction(digestRecoveryJournal, { syncDirectory() {} }), /backup digest/);
  assert.equal(await readFile(digestRecoveryOutput, "utf8"), "new output");
  assert.equal(await readFile(digestRecoveryBackup, "utf8"), "corrupted backup");
  await access(digestRecoveryJournal);

  const committedDigestOutput = join(directory, "committed-digest-recovery.txt");
  const committedDigestBackup = `${committedDigestOutput}.brera-generator-transaction-committed.bak`;
  const committedDigestJournal = join(directory, ".brera-generator-transaction-committed-digest.json");
  await writeFile(committedDigestBackup, "corrupted backup");
  await writeFile(committedDigestJournal, `${JSON.stringify({
    version: 1,
    phase: "committed",
    entries: [{
      output: committedDigestOutput,
      temporary: `${committedDigestOutput}.tmp`,
      backup: committedDigestBackup,
      digest: createHash("sha256").update("new output").digest("hex"),
      originalDigest: createHash("sha256").update("old output").digest("hex"),
      hadOutput: true,
      backedUp: true,
      published: true,
    }],
  })}\n`);
  await assert.rejects(recoverGeneratorTransaction(committedDigestJournal, { syncDirectory() {} }), /backup digest/);
  await assert.rejects(access(committedDigestOutput), { code: "ENOENT" });
  assert.equal(await readFile(committedDigestBackup, "utf8"), "corrupted backup");
  await access(committedDigestJournal);

  const mixedDir = join(directory, "committed-mixed");
  await mkdir(mixedDir);
  const mixedJournal = join(mixedDir, "transaction.json");
  const mixedEntries = await Promise.all(["a", "b"].map(async (name) => {
    const output = join(mixedDir, name);
    const backup = `${output}.bak`;
    await writeFile(backup, `old ${name}`);
    if (name === "b") await writeFile(output, `new ${name}`);
    return {
      output, backup, temporary: `${output}.tmp`,
      digest: createHash("sha256").update(`new ${name}`).digest("hex"),
      originalDigest: createHash("sha256").update(`old ${name}`).digest("hex"),
      hadOutput: true, backedUp: true, published: true,
    };
  }));
  await writeFile(mixedJournal, JSON.stringify({ version: 1, phase: "committed", entries: mixedEntries }));
  await assert.rejects(recoverGeneratorTransaction(mixedJournal, { syncDirectory() {} }), /mixed publication requires manual recovery/);
  await assert.rejects(access(mixedEntries[0].output), { code: "ENOENT" });
  assert.equal(await readFile(mixedEntries[1].output, "utf8"), "new b");
  for (const entry of mixedEntries) await access(entry.backup);
  await access(mixedJournal);

  const committedRecoveryOutput = join(directory, "committed-recovery.txt");
  const committedRecoveryBackup = `${committedRecoveryOutput}.brera-generator-transaction-valid.bak`;
  const committedRecoveryJournal = join(directory, ".brera-generator-transaction-valid.json");
  await writeFile(committedRecoveryBackup, "old output");
  await writeFile(committedRecoveryJournal, `${JSON.stringify({
    version: 1,
    phase: "committed",
    entries: [{
      output: committedRecoveryOutput,
      temporary: `${committedRecoveryOutput}.tmp`,
      backup: committedRecoveryBackup,
      digest: createHash("sha256").update("new output").digest("hex"),
      originalDigest: createHash("sha256").update("old output").digest("hex"),
      hadOutput: true,
      backedUp: true,
      published: true,
    }],
  })}\n`);
  const committedRecoverySyncs = [];
  await recoverGeneratorTransaction(committedRecoveryJournal, { syncDirectory(path) { committedRecoverySyncs.push(path); } });
  assert.equal(await readFile(committedRecoveryOutput, "utf8"), "old output");
  assert.ok(committedRecoverySyncs.includes(directory));
  await assert.rejects(access(committedRecoveryBackup), { code: "ENOENT" });
  await assert.rejects(access(committedRecoveryJournal), { code: "ENOENT" });

  const interruptedFallbackOutput = join(directory, "interrupted-fallback.txt");
  const interruptedFallbackBackup = `${interruptedFallbackOutput}.brera-generator-transaction-interrupted.bak`;
  const interruptedFallbackJournal = join(directory, ".brera-generator-transaction-interrupted.json");
  await writeFile(interruptedFallbackBackup, "old output");
  await writeFile(interruptedFallbackJournal, `${JSON.stringify({
    version: 1,
    phase: "committed",
    entries: [{
      output: interruptedFallbackOutput,
      temporary: `${interruptedFallbackOutput}.tmp`,
      backup: interruptedFallbackBackup,
      digest: createHash("sha256").update("new output").digest("hex"),
      originalDigest: createHash("sha256").update("old output").digest("hex"),
      hadOutput: true,
      backedUp: true,
      published: true,
    }],
  })}\n`);
  await assert.rejects(recoverGeneratorTransaction(interruptedFallbackJournal, {
    syncDirectory() {},
    async linkFile(source, destination) {
      if (source === interruptedFallbackBackup) throw new Error("interrupted before committed fallback restore");
      return link(source, destination);
    },
  }), /interrupted before/);
  await assert.rejects(access(interruptedFallbackOutput), { code: "ENOENT" });
  await access(interruptedFallbackBackup);
  const pendingFallback = JSON.parse(await readFile(interruptedFallbackJournal, "utf8"));
  assert.equal(pendingFallback.entries[0].fallbackRestorePending, true);
  const interruptedFallbackSyncs = [];
  await recoverGeneratorTransaction(interruptedFallbackJournal, { syncDirectory(path) { interruptedFallbackSyncs.push(path); } });
  assert.equal(await readFile(interruptedFallbackOutput, "utf8"), "old output");
  assert.ok(interruptedFallbackSyncs.includes(directory));
  await assert.rejects(access(interruptedFallbackBackup), { code: "ENOENT" });
  await assert.rejects(access(interruptedFallbackJournal), { code: "ENOENT" });

  const partialFallbackOutputs = [join(directory, "partial-fallback-a.txt"), join(directory, "partial-fallback-b.txt")];
  const partialFallbackBackups = partialFallbackOutputs.map((output) => `${output}.brera-generator-transaction-partial.bak`);
  const partialFallbackJournal = join(directory, ".brera-generator-transaction-partial.json");
  await Promise.all(partialFallbackBackups.map((backup) => writeFile(backup, "old output")));
  await writeFile(partialFallbackJournal, `${JSON.stringify({
    version: 1,
    phase: "committed",
    entries: partialFallbackOutputs.map((output, index) => ({
      output,
      temporary: `${output}.tmp`,
      backup: partialFallbackBackups[index],
      digest: createHash("sha256").update("new output").digest("hex"),
      originalDigest: createHash("sha256").update("old output").digest("hex"),
      hadOutput: true,
      backedUp: true,
      published: true,
    })),
  })}\n`);
  await assert.rejects(recoverGeneratorTransaction(partialFallbackJournal, {
    syncDirectory() {},
    async linkFile(source, destination) {
      await link(source, destination);
      if (source === partialFallbackBackups[0]) throw new Error("interrupted after partial fallback restore");
    },
  }), /interrupted after partial/);
  assert.equal(await readFile(partialFallbackOutputs[0], "utf8"), "old output");
  await access(partialFallbackBackups[0]);
  await assert.rejects(access(partialFallbackOutputs[1]), { code: "ENOENT" });
  await access(partialFallbackBackups[1]);
  await rm(partialFallbackOutputs[0]);
  await writeFile(partialFallbackOutputs[0], "conflicting output");
  await assert.rejects(recoverGeneratorTransaction(partialFallbackJournal, { syncDirectory() {} }), /manual recovery/);
  assert.equal(await readFile(partialFallbackOutputs[0], "utf8"), "conflicting output");
  await rm(partialFallbackOutputs[0]);
  await link(partialFallbackBackups[0], partialFallbackOutputs[0]);
  await recoverGeneratorTransaction(partialFallbackJournal, { syncDirectory() {} });
  for (const output of partialFallbackOutputs) assert.equal(await readFile(output, "utf8"), "old output");
  for (const backup of partialFallbackBackups) await assert.rejects(access(backup), { code: "ENOENT" });
  await assert.rejects(access(partialFallbackJournal), { code: "ENOENT" });

  for (const [name, targetExists] of [["live-symlink", true], ["dangling-symlink", false]]) {
    const output = join(directory, `${name}.txt`);
    const target = join(directory, `${name}-target.txt`);
    const backup = `${output}.brera-generator-transaction-${name}.bak`;
    const journal = join(directory, `.brera-generator-transaction-${name}.json`);
    if (targetExists) await writeFile(target, "external target");
    try {
      await symlink(target, output);
    } catch (error) {
      if (process.platform !== "win32" || !["EPERM", "EACCES"].includes(error?.code)) throw error;
      continue;
    }
    await writeFile(backup, "old output");
    await writeFile(journal, `${JSON.stringify({
      version: 1,
      phase: "committed",
      entries: [{
        output,
        temporary: `${output}.tmp`,
        backup,
        digest: createHash("sha256").update("new output").digest("hex"),
        originalDigest: createHash("sha256").update("old output").digest("hex"),
        hadOutput: true,
        backedUp: true,
        published: true,
      }],
    })}\n`);
    await assert.rejects(recoverGeneratorTransaction(journal, { syncDirectory() {} }), /publication conflict requires manual recovery/);
    assert.equal(await readlink(output), target);
    if (targetExists) assert.equal(await readFile(target, "utf8"), "external target");
    assert.equal(await readFile(backup, "utf8"), "old output");
    await access(journal);
  }

  const preflightOutputA = join(directory, "preflight-a.txt");
  const preflightOutputB = join(directory, "preflight-b.txt");
  const preflightBackupA = `${preflightOutputA}.brera-generator-transaction-preflight-a.bak`;
  const preflightBackupB = `${preflightOutputB}.brera-generator-transaction-preflight-b.bak`;
  const preflightJournal = join(directory, ".brera-generator-transaction-preflight.json");
  await writeFile(preflightBackupA, "old a");
  await writeFile(preflightOutputB, "new b");
  await writeFile(preflightBackupB, "corrupted b");
  await writeFile(preflightJournal, `${JSON.stringify({
    version: 1,
    phase: "publishing",
    entries: [
      {
        output: preflightOutputA,
        temporary: `${preflightOutputA}.tmp`,
        backup: preflightBackupA,
        digest: createHash("sha256").update("new a").digest("hex"),
        originalDigest: createHash("sha256").update("old a").digest("hex"),
        hadOutput: true,
        backedUp: true,
        published: true,
      },
      {
        output: preflightOutputB,
        temporary: `${preflightOutputB}.tmp`,
        backup: preflightBackupB,
        digest: createHash("sha256").update("new b").digest("hex"),
        originalDigest: createHash("sha256").update("old b").digest("hex"),
        hadOutput: true,
        backedUp: true,
        published: true,
      },
    ],
  })}\n`);
  await assert.rejects(recoverGeneratorTransaction(preflightJournal, { syncDirectory() {} }), /backup digest/);
  await assert.rejects(access(preflightOutputA), { code: "ENOENT" });
  assert.equal(await readFile(preflightOutputB, "utf8"), "new b");
  await access(preflightBackupA);
  await access(preflightBackupB);
  await access(preflightJournal);

  const project = join(directory, "project");
  await mkdir(project);
  await Promise.all(["A.erb", "Z.erb", "a.erb", "Å.erb"].map((name) => writeFile(join(project, name), name)));
  await exec(process.execPath, [join(root, "tools/gen-http-project-index.mjs"), project], { cwd: directory });
  const index = JSON.parse(await readFile(join(project, ".brera-project.json"), "utf8"));
  assert.deepEqual(index.files, ["A.erb", "Z.erb", "a.erb", "Å.erb"].sort());

  if (process.platform !== "win32") {
    const standardProject = join(directory, "standard-project");
    await mkdir(join(standardProject, "ERB"), { recursive: true });
    await mkdir(join(standardProject, "unrelated"));
    await writeFile(join(standardProject, "ERB", "MAIN.ERB"), "@MAIN\nRETURN\n");
    await chmod(join(standardProject, "unrelated"), 0);
    try {
      await exec(process.execPath, [join(root, "tools/gen-http-project-index.mjs"), standardProject], { cwd: directory });
    } finally {
      await chmod(join(standardProject, "unrelated"), 0o700);
    }
    assert.deepEqual(JSON.parse(await readFile(join(standardProject, ".brera-project.json"), "utf8")).files, ["ERB/MAIN.ERB"]);
    const manifest = await readFile(join(standardProject, ".brera-project.json"));
    const pack = await readFile(join(standardProject, ".brera-project.msgpack"));
    await writeFile(join(standardProject, "ERB", "BAD\\NAME.ERB"), "@BAD\nRETURN\n");
    await assert.rejects(
      exec(process.execPath, [join(root, "tools/gen-http-project-index.mjs"), standardProject], { cwd: directory }),
      /filename contains a backslash/,
    );
    assert.deepEqual(await readFile(join(standardProject, ".brera-project.json")), manifest);
    assert.deepEqual(await readFile(join(standardProject, ".brera-project.msgpack")), pack);
  }
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("generator output ok");
