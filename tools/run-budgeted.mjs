import { spawn, spawnSync } from "node:child_process";
import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { terminateWindowsTree } from "./process-tree.mjs";

const isMain = resolve(process.argv[1] ?? "") === resolve(fileURLToPath(import.meta.url));
const MAX_TIMER_DELAY_MS = 2_147_483_647;

if (isMain) {
  const options = parseArguments(process.argv.slice(2));
  const result = await runBudgeted(options);
  process.exitCode = result.status;
}

export async function runBudgeted(options) {
  const killGraceMs = 1_000;
  const drainGraceMs = 5_000;
  const started = performance.now();
  const samples = [];
  const linux = process.platform === "linux";
  const windows = process.platform === "win32";
  const affinity = linux ? cpuAffinity(options.cpus) : null;
  const command = affinity
    ? ["taskset", "-c", affinity, options.command, ...options.arguments]
    : [options.command, ...options.arguments];
  const child = spawn(command[0], command.slice(1), {
    cwd: options.cwd ?? process.cwd(),
    detached: linux,
    env: {
      ...process.env,
      BRERA_CPU_BUDGET: String(options.cpus),
      CARGO_BUILD_JOBS: String(options.cpus),
      GOMAXPROCS: String(options.cpus),
      UV_THREADPOOL_SIZE: String(Math.max(1, options.cpus)),
    },
    stdio: "inherit",
  });
  let reason = null;
  let peakRssBytes = 0;
  let peakProcesses = [];
  let termination = null;
  let terminationError = null;
  let resolveTermination;
  const terminationComplete = new Promise((resolveComplete) => {
    resolveTermination = resolveComplete;
  });
  const groupAlive = () => {
    if (!linux || !child.pid) return false;
    try {
      process.kill(-child.pid, 0);
      return true;
    } catch (error) {
      return error?.code !== "ESRCH";
    }
  };
  const childExited = () => child.exitCode !== null || child.signalCode !== null;
  const waitForChildExit = (timeoutMs) => new Promise((resolveWait) => {
    if (childExited()) {
      resolveWait(true);
      return;
    }
    let timer;
    const done = () => {
      if (timer) clearTimeout(timer);
      child.off("close", done);
      child.off("error", done);
      resolveWait(childExited());
    };
    child.once("close", done);
    child.once("error", done);
    timer = setTimeout(() => {
      child.off("close", done);
      child.off("error", done);
      resolveWait(childExited());
    }, timeoutMs);
  });
  const signalGroup = (signal) => {
    if (linux && child.pid) {
      try {
        process.kill(-child.pid, signal);
        return Promise.resolve({ ok: true });
      } catch (error) {
        if (error?.code === "ESRCH") return Promise.resolve({ ok: true });
        try { child.kill(signal); } catch (childError) { terminationError ??= childError; }
        return Promise.resolve({ ok: false, error });
      }
    }
    if (windows && child.pid) {
      return terminateWindowsTree(child, true);
    }
    try {
      child.kill(signal);
      return Promise.resolve({ ok: true });
    } catch (error) {
      terminationError ??= error;
      return Promise.resolve({ ok: false, error });
    }
  };
  const inspectProcessGroup = async () => {
    const entries = await readdir("/proc").catch(() => null);
    if (!entries) return { complete: false, live: true };
    let complete = true;
    let live = false;
    await Promise.all(entries
      .filter((entry) => isPid(Number(entry)))
      .map(async (entry) => {
        const stat = await readFile(`/proc/${entry}/stat`, "utf8").catch((error) => {
          if (error?.code !== "ENOENT") complete = false;
          return "";
        });
        const endOfCommand = stat.lastIndexOf(") ");
        if (endOfCommand < 0) return;
        const fields = stat.slice(endOfCommand + 2).split(" ");
        if (Number(fields[2]) === child.pid && fields[0] !== "Z") live = true;
      }));
    return { complete, live };
  };
  const groupHasLiveProcess = async () => {
    if (!groupAlive()) return false;
    const state = await inspectProcessGroup();
    return !state.complete || state.live;
  };
  const waitForGroupDrained = async (timeoutMs) => {
    if (!linux) {
      const deadline = performance.now() + timeoutMs;
      while (!childExited() && performance.now() < deadline) {
        await new Promise((resolveWait) => setTimeout(resolveWait, 25));
      }
      return childExited();
    }
    const deadline = performance.now() + timeoutMs;
    while (groupAlive() && performance.now() < deadline) {
      await new Promise((resolveWait) => setTimeout(resolveWait, 25));
    }
    if (!groupAlive()) return true;
    const state = await inspectProcessGroup();
    return state.complete && !state.live;
  };
  const terminateGroup = () => {
    if (termination) return termination;
    termination = (async () => {
      const first = await signalGroup(windows ? "SIGKILL" : "SIGTERM");
      if (!first.ok) {
        terminationError ??= first.error ?? new Error("process tree termination failed");
        if (windows) await waitForChildExit(drainGraceMs);
        return false;
      }
      if (windows) return await waitForChildExit(drainGraceMs);
      if (await waitForGroupDrained(killGraceMs)) return true;
      const forced = await signalGroup("SIGKILL");
      if (!forced.ok) {
        terminationError ??= forced.error ?? new Error("process tree force termination failed");
        return false;
      }
      return waitForGroupDrained(drainGraceMs);
    })();
    return termination;
  };
  const stop = (nextReason) => {
    if (reason !== null) return;
    reason = nextReason;
    const terminating = terminateGroup();
    if (windows) resolveTermination(terminating);
  };
  const interrupt = (signal) => stop(signal.toLowerCase());
  const onSigint = () => interrupt("SIGINT");
  const onSigterm = () => interrupt("SIGTERM");
  process.once("SIGINT", onSigint);
  process.once("SIGTERM", onSigterm);
  let samplePromise = Promise.resolve();
  let sampling = false;
  const sample = () => {
    if (sampling) return;
    sampling = true;
    samplePromise = (async () => {
      const elapsedMs = performance.now() - started;
      let rssBytes = 0;
      if (linux && child.pid) {
        const memory = await processTreeMemory(child.pid);
        rssBytes = memory.rssBytes;
        if (rssBytes > peakRssBytes) {
          peakRssBytes = rssBytes;
          peakProcesses = memory.processes;
        }
      }
      samples.push({ elapsedMs: Math.round(elapsedMs), rssBytes });
      if (elapsedMs > options.wallMs) stop("wall-time");
      if (rssBytes > options.rssBytes) stop("rss");
    })().finally(() => {
      sampling = false;
    });
  };
  const timer = setInterval(sample, Math.min(options.sampleMs, MAX_TIMER_DELAY_MS));
  timer.unref();
  sample();
  let wallTimer;
  const checkWallTime = () => {
    const remaining = options.wallMs - (performance.now() - started);
    if (remaining <= 0) {
      if (!childExited()) stop("wall-time");
    } else {
      wallTimer = setTimeout(checkWallTime, Math.min(remaining, MAX_TIMER_DELAY_MS));
    }
  };
  checkWallTime();
  const childExit = new Promise((resolveExit) => {
    child.once("error", (error) => resolveExit({ code: null, signal: null, error }));
    child.once("exit", (code, signal) => resolveExit({ code, signal, error: null }));
  });
  const exit = windows
    ? await Promise.race([
        childExit,
        terminationComplete.then(() => ({ code: child.exitCode, signal: child.signalCode, error: null })),
      ])
    : await childExit;
  if (windows && !childExited()) child.unref();
  clearInterval(timer);
  clearTimeout(wallTimer);
  if (reason === null && performance.now() - started > options.wallMs) reason = "wall-time";
  let cleanupScopeDrained = true;
  try {
    await samplePromise;
    if (reason === null && await groupHasLiveProcess()) {
      reason = "process-tree";
      void terminateGroup();
    }
    if (termination) cleanupScopeDrained = await termination;
    if (linux && child.pid) {
      const memory = await processTreeMemory(child.pid);
      if (memory.rssBytes > peakRssBytes) {
        peakRssBytes = memory.rssBytes;
        peakProcesses = memory.processes;
      }
    }
    if (termination) cleanupScopeDrained = (await termination) && cleanupScopeDrained;
  } catch (error) {
    cleanupScopeDrained = false;
    terminationError ??= error;
  } finally {
    process.off("SIGINT", onSigint);
    process.off("SIGTERM", onSigterm);
  }
  if (terminationError) cleanupScopeDrained = false;
  if (!cleanupScopeDrained && !terminationError) {
    terminationError = new Error("process tree did not drain");
  }
  const elapsedMs = performance.now() - started;
  const report = {
    version: 1,
    name: options.name,
    command,
    limits: {
      wallMs: options.wallMs,
      rssBytes: options.rssBytes,
      cpus: options.cpus,
    },
    enforcement: {
      wallTime: true,
      rss: linux ? "sampled" : "unsupported",
      cpuAffinity: affinity !== null,
      processCleanup: linux ? "process-group" : windows ? "taskkill" : "child-only",
      detachedDescendants: false,
    },
    elapsedMs: Math.round(elapsedMs),
    peakRssBytes,
    peakProcesses,
    reason,
    cleanupScopeDrained,
    cleanupError: terminationError?.message ?? null,
    exit: {
      code: exit.code,
      signal: exit.signal,
      error: exit.error?.message ?? null,
    },
    samples,
  };
  const output = resolve(options.output ?? `build/soak/${slug(options.name)}-budget.json`);
  await mkdir(dirname(output), { recursive: true });
  await writeFile(output, `${JSON.stringify(report, null, 2)}\n`);
  if (!cleanupScopeDrained) {
    console.error(`${options.name} process tree cleanup failed; report: ${output}`);
    return { status: 1, report };
  }
  if (reason !== null) {
    console.error(`${options.name} exceeded ${reason} budget; report: ${output}`);
    return { status: 1, report };
  }
  if (exit.error) {
    console.error(exit.error.message);
    return { status: 1, report };
  }
  return { status: exit.code ?? 1, report };
}

export function parseArguments(arguments_) {
  const separator = arguments_.indexOf("--");
  if (separator < 0 || separator === arguments_.length - 1) usage();
  const flagArguments = arguments_.slice(0, separator);
  if (flagArguments.length % 2 !== 0) usage();
  const pairs = [];
  for (let index = 0; index < flagArguments.length; index += 2) {
    const name = flagArguments[index];
    if (!name.startsWith("--")) usage();
    pairs.push([name.slice(2), flagArguments[index + 1]]);
  }
  const flags = Object.fromEntries(pairs);
  const wallMs = positiveInteger(flags["wall-ms"], "wall-ms");
  const rssMib = positiveInteger(flags["rss-mib"], "rss-mib");
  const cpus = positiveInteger(flags.cpus, "cpus");
  const command = arguments_[separator + 1];
  return {
    name: flags.name ?? basename(command),
    wallMs,
    rssBytes: rssMib * 1024 * 1024,
    cpus,
    sampleMs: flags["sample-ms"] === undefined
      ? 250
      : positiveInteger(flags["sample-ms"], "sample-ms"),
    output: flags.output,
    command,
    arguments: arguments_.slice(separator + 2),
  };
}

export async function processTreeRss(rootPid) {
  return (await processTreeMemory(rootPid)).rssBytes;
}

export async function processTreeMemory(rootPid) {
  const pending = [rootPid];
  const seen = new Set();
  const processes = [];
  let bytes = 0;
  while (pending.length > 0) {
    const pid = pending.pop();
    if (!isPid(pid) || seen.has(pid)) continue;
    seen.add(pid);
    const [status, tasks] = await Promise.all([
      readFile(`/proc/${pid}/status`, "utf8").catch(() => ""),
      readdir(`/proc/${pid}/task`, "utf8").catch(() => []),
    ]);
    const rss = /^VmRSS:\s+(\d+)\s+kB$/mu.exec(status);
    if (rss) {
      const rssBytes = Number(rss[1]) * 1024;
      bytes += rssBytes;
      processes.push({
        pid,
        parentPid: Number(/^PPid:\s+(\d+)$/mu.exec(status)?.[1] ?? 0),
        name: /^Name:\s+(.+)$/mu.exec(status)?.[1] ?? "",
        rssBytes,
      });
    }
    const children = await Promise.all(
      tasks
        .filter((task) => isPid(Number(task)))
        .map((task) =>
          readFile(`/proc/${pid}/task/${task}/children`, "utf8").catch(() => ""),
        ),
    );
    for (const childrenFile of children) {
      for (const child of childrenFile.trim().split(/\s+/u)) {
        const childPid = Number(child);
        if (isPid(childPid)) pending.push(childPid);
      }
    }
  }
  return { rssBytes: bytes, processes };
}

function isPid(value) {
  return Number.isSafeInteger(value) && value > 0;
}

function cpuAffinity(count) {
  if (spawnSync("taskset", ["--version"], { stdio: "ignore" }).status !== 0) return null;
  const status = spawnSync("cat", ["/proc/self/status"], { encoding: "utf8" });
  const allowed = /^Cpus_allowed_list:\s*(.+)$/mu.exec(status.stdout)?.[1]?.trim();
  if (!allowed) return null;
  const cpus = expandCpuList(allowed).slice(0, count);
  return cpus.length > 0 ? cpus.join(",") : null;
}

function expandCpuList(value) {
  return value.split(",").flatMap((part) => {
    const [first, last = first] = part.split("-").map(Number);
    if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last) || last < first) return [];
    return Array.from({ length: last - first + 1 }, (_, index) => first + index);
  });
}

function positiveInteger(value, name) {
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number <= 0) throw new Error(`${name} must be a positive integer`);
  return number;
}

function slug(value) {
  return value.toLowerCase().replace(/[^a-z0-9]+/gu, "-").replace(/^-|-$/gu, "");
}

function usage() {
  throw new Error(
    "usage: node tools/run-budgeted.mjs --name NAME --wall-ms MS --rss-mib MIB --cpus N -- COMMAND [ARGS...]",
  );
}
