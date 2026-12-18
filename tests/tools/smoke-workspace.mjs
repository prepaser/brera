import { cp, lstat, mkdir, readFile, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { linuxProcessStartTime as processStartTime } from "../../tools/process-files.mjs";

export { processStartTime };

export async function createSmokeWorkspace(root, directory) {
  const workspace = join(directory, "workspace");
  await mkdir(join(workspace, "build", "runtime", "wasm"), { recursive: true });
  for (const name of ["cmd", "internal", "tools", "runtime", "Cargo.toml", "LICENSE", "go.mod", "go.sum", "package.json"]) {
    await cp(join(root, name), join(workspace, name), { recursive: true });
  }
  await symlink(join(root, "node_modules"), join(workspace, "node_modules"), process.platform === "win32" ? "junction" : "dir");
  await Promise.all([
    writeFile(join(workspace, "build", "runtime", "worker.js"), "globalThis.__BRERA_SMOKE_WORKER__=true;\n"),
    writeFile(join(workspace, "build", "runtime", "ui.js"), "globalThis.__BRERA_SMOKE_UI__=true;\n"),
    writeFile(join(workspace, "build", "runtime", "wasm", "brera_wasm.wasm"), Buffer.from([0, 97, 115, 109, 1, 0, 0, 0])),
  ]);
  return workspace;
}

async function ownerIsAlive(owner) {
  if (!Number.isSafeInteger(owner?.pid) || owner.pid <= 0) return false;
  try { process.kill(owner.pid, 0); } catch { return false; }
  const actualStartTime = await processStartTime(owner.pid);
  return !owner.startTime || !actualStartTime || owner.startTime === actualStartTime;
}

export async function reclaimSmokeDirectories(buildRoot, prefix) {
  for (const name of await readdir(buildRoot)) {
    if (!name.startsWith(prefix)) continue;
    const path = join(buildRoot, name);
    const entry = await lstat(path);
    if (!entry.isDirectory()) continue;
    let owner;
    try {
      owner = JSON.parse(await readFile(join(path, ".smoke-lock"), "utf8"));
    } catch {}
    if (!owner || await ownerIsAlive(owner)) continue;
    await rm(path, { recursive: true, force: true });
  }
}
