import { execFile } from "node:child_process";
import { open, readFile, readlink, rename } from "node:fs/promises";
import { dirname } from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

export function processIsRunning(pid) {
  if (!Number.isSafeInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error?.code === "EPERM";
  }
}

export function formatWindowsProcessStartTime(value) {
  const text = String(value ?? "").trim();
  if (!/^\d+$/u.test(text)) return null;
  try {
    const fileTime = BigInt(text);
    if (fileTime <= 0n || fileTime > 0xffffffffffffffffn) return null;
    return fileTime.toString(16).padStart(16, "0");
  } catch {
    return null;
  }
}

export async function processStartTime(pid, { platforms = ["linux", "darwin", "win32"] } = {}) {
  if (!Number.isSafeInteger(pid) || pid <= 0) return null;
  if (process.platform === "linux" && platforms.includes("linux")) {
    try {
      const stat = await readFile(`/proc/${pid}/stat`, "utf8");
      return stat.slice(stat.lastIndexOf(")") + 2).trim().split(/\s+/)[19] ?? null;
    } catch {
      return null;
    }
  }
  if (process.platform === "darwin" && platforms.includes("darwin")) {
    try {
      const { stdout } = await execFileAsync("ps", ["-o", "lstart=", "-p", String(pid)]);
      return stdout.trim() || null;
    } catch {
      return null;
    }
  }
  if (process.platform === "win32" && platforms.includes("win32")) {
    try {
      const { stdout } = await execFileAsync("powershell.exe", [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        `$process = Get-Process -Id ${pid} -ErrorAction Stop; [Console]::Out.WriteLine($process.StartTime.ToFileTimeUtc().ToString([Globalization.CultureInfo]::InvariantCulture))`,
      ], { windowsHide: true });
      return formatWindowsProcessStartTime(stdout);
    } catch {
      return null;
    }
  }
  return null;
}

export const linuxProcessStartTime = (pid) => processStartTime(pid, { platforms: ["linux"] });
export const portableProcessStartTime = processStartTime;

export async function processScope() {
  if (process.platform !== "linux") return null;
  try {
    const [bootId, pidNamespace] = await Promise.all([
      readFile("/proc/sys/kernel/random/boot_id", "utf8"),
      readlink("/proc/self/ns/pid"),
    ]);
    const boot = bootId.trim();
    const namespace = pidNamespace.trim();
    return boot && namespace ? `${boot}/${namespace}` : null;
  } catch {
    return null;
  }
}

export function ownerStatus(owner, { actualStartTime = null, running = false, ageMs = 0, leaseMs = 0, currentScope = null } = {}) {
  const scopeKnown = typeof owner?.scope === "string" && typeof currentScope === "string";
  const foreignScope = scopeKnown && owner.scope !== currentScope;
  const identityKnown = !foreignScope
    && typeof owner?.startTime === "string"
    && owner.startTime.length > 0
    && typeof actualStartTime === "string"
    && actualStartTime.length > 0;
  if (foreignScope) return "unknown";
  if (identityKnown && owner.startTime !== actualStartTime) return "mismatch";
  if (running) return identityKnown ? "alive" : "unknown";
  if (scopeKnown && !running) return "dead";
  return ageMs < leaseMs ? "unknown" : "dead";
}

export function ownerAlive(owner, options = {}) {
  return ownerStatus(owner, options) === "alive";
}

export async function syncFile(path) {
  const handle = await open(path, "r+");
  try {
    await handle.sync();
  } finally {
    await handle.close();
  }
}

export async function syncDirectory(path) {
  if (process.platform === "win32") return;
  let handle;
  try {
    handle = await open(path, "r");
    await handle.sync();
  } catch (error) {
    if (!["EINVAL", "ENOTSUP", "EPERM"].includes(error?.code)) throw error;
  } finally {
    await handle?.close();
  }
}

export async function durableRename(source, destination, renameFile = rename, syncParent = syncDirectory) {
  await renameFile(source, destination);
  await Promise.all([...new Set([dirname(source), dirname(destination)])].map((path) => syncParent(path)));
}
