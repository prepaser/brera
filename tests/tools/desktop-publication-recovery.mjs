import assert from "node:assert/strict";
import { access, mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { publishDesktop as publishDesktopImpl, recoverOrphans } from "../../tools/build-desktop.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-desktop-recovery-");
const publicationLockDir = join(directory, "publication-locks");
const publishDesktop = (options) => publishDesktopImpl({
  ...options,
  recoverySettings: {
    buildDir: options.journalDir ?? directory,
    publicationLockDir,
    lock: "direct",
    binary: options.artifacts[0]?.name ?? "brera",
    allName: options.artifacts[0]?.name ?? "brera",
    outputDir: options.outputDir,
    outputHTML: options.outputHTML,
    ...options.recoverySettings,
    publicationLockDir: options.recoverySettings?.publicationLockDir ?? publicationLockDir,
  },
});

try {
  const aliasStaging = join(directory, "alias-staging");
  const aliasOutput = join(directory, "alias-output");
  await Promise.all([mkdir(aliasStaging), mkdir(aliasOutput)]);
  await Promise.all([writeFile(join(aliasStaging, "brera"), "binary"), writeFile(join(aliasStaging, "brera.html"), "html")]);
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(aliasStaging, "brera") }],
      outputDir: aliasOutput,
      stagedHTML: join(aliasStaging, "brera.html"),
      outputHTML: join(aliasOutput, "brera"),
      journalDir: directory,
    }),
    /aliases artifact path/,
  );
  await access(join(aliasStaging, "brera"));
  await assert.rejects(access(join(aliasOutput, "brera")), { code: "ENOENT" });

  const staging = join(directory, "staging");
  const outputDir = join(directory, "output");
  const outputHTML = join(directory, "brera.html");
  await Promise.all([mkdir(staging), mkdir(outputDir)]);
  await Promise.all([
    writeFile(join(staging, "brera"), "new binary"),
    writeFile(join(staging, "brera.html"), "new html"),
    writeFile(join(outputDir, "brera"), "old binary"),
    writeFile(outputHTML, "old html"),
  ]);
  await assert.rejects(
    publishDesktop({
      artifacts: [{ name: "brera", staged: join(staging, "brera") }],
      outputDir,
      stagedHTML: join(staging, "brera.html"),
      outputHTML,
      journalDir: directory,
      async renameFile(source, destination) {
        if (destination === outputHTML) {
          await writeFile(join(outputDir, "brera"), "external binary");
          throw new Error("injected HTML failure");
        }
        await rename(source, destination);
      },
    }),
    /requires manual recovery/,
  );
  assert.equal(await readFile(join(outputDir, "brera"), "utf8"), "external binary");
  assert.equal((await readdir(outputDir)).some((name) => name.includes("-backup-")), true);
  assert.equal((await readdir(directory)).some((name) => name.startsWith(".desktop-direct-transaction-")), true);

  const malformedRoot = join(directory, "malformed");
  const malformedOutput = join(malformedRoot, "output");
  const malformedBackup = join(malformedOutput, ".test-brera-backup-malformed");
  const malformedPending = join(malformedOutput, ".test-brera-publish-malformed");
  await Promise.all([mkdir(malformedBackup, { recursive: true }), mkdir(malformedPending, { recursive: true })]);
  await writeFile(join(malformedBackup, "previous"), "old binary");
  const journal = join(malformedRoot, ".desktop-test-transaction-malformed.json");
  const stagingEvidence = join(malformedRoot, ".test-staging-evidence");
  await mkdir(stagingEvidence);
  await writeFile(join(stagingEvidence, "partial"), "partial generation");
  await writeFile(journal, "{");
  const settings = {
    buildDir: malformedRoot,
    lock: "test",
    staging: ".test-staging-",
    binary: "brera",
    allName: "brera",
    outputDir: malformedOutput,
    outputHTML: join(malformedRoot, "brera.html"),
  };
  await assert.rejects(recoverOrphans({ ...settings, publicationLockDir }), /requires manual recovery/);
  await access(journal);
  await access(join(malformedBackup, "previous"));
  await access(join(stagingEvidence, "partial"));
  assert.equal((await readdir(malformedPending)).length, 0);
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("desktop publication recovery ok");
