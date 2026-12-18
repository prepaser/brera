import assert from "node:assert/strict";
import { copyFile, mkdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

import { runCommand } from "../lib/process.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";

const root = resolve(import.meta.dirname, "../..");
const work = await makeWorkspaceTemp("brera-builtin-registry-");
const spec = "spec/builtins.json";

try {
  await mkdir(join(work, "spec"));
  await Promise.all([
    copyFile(join(root, spec), join(work, spec)),
    symlink(join(root, "tests"), join(work, "tests"), "dir"),
  ]);
  await runCommand(process.execPath, [join(root, "tools/gen-builtin-registry.mjs")], {
    cwd: work,
  });
  assert.equal(
    await readFile(join(work, spec), "utf8"),
    await readFile(join(root, spec), "utf8"),
    `${spec} is stale; run npm run gen:builtins`,
  );
  const changed = JSON.parse(await readFile(join(work, spec), "utf8"));
  const builtin = changed.builtins.find(entry => entry.conformance.normal.length > 0);
  assert.ok(builtin, "missing conformance fixture subject");
  builtin.conformance = { normal: [], boundary: [], error: [] };
  await writeFile(join(work, spec), `${JSON.stringify(changed, null, 2)}\n`);
  await runCommand(process.execPath, [join(root, "tools/gen-builtin-registry.mjs")], { cwd: work });
  assert.equal(
    await readFile(join(work, spec), "utf8"),
    await readFile(join(root, spec), "utf8"),
    "conformance metadata must be rebuilt from fixtures, not copied from the registry",
  );
} finally {
  await rm(work, { recursive: true, force: true });
}

console.log("builtin registry freshness ok");
