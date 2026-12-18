import { spawn } from "node:child_process";

const windowsTerminationTimeoutMs = 2_000;

export function terminateWindowsTree(child, force = false, spawnProcess = spawn) {
  if (!child?.pid || child.exitCode != null || child.signalCode != null) {
    return Promise.resolve({
      ok: false,
      treeUnknown: true,
      error: new Error(child?.pid ? "process tree root already exited" : "process tree has no PID"),
    });
  }
  return new Promise((resolve) => {
    let settled = false;
    let timer;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      resolve(result);
    };
    const fallback = (cause, status = "error") => {
      if (settled) return;
      let fallbackError;
      try {
        if (!child.kill(force ? "SIGKILL" : "SIGTERM")) fallbackError = new Error("child process kill was not accepted");
      } catch (error) {
        fallbackError = error;
      }
      finish({
        ok: false,
        treeUnknown: true,
        error: new Error(`taskkill failed (${status})`, { cause: fallbackError ?? cause }),
      });
    };
    let killer;
    try {
      killer = spawnProcess("taskkill", ["/pid", String(child.pid), "/t", ...(force ? ["/f"] : [])], { stdio: "ignore", windowsHide: true });
    } catch (error) {
      fallback(error);
      return;
    }
    killer.once("error", (error) => fallback(error));
    killer.once("exit", (code, signal) => {
      if (settled) return;
      if (code === 0) finish({ ok: true, treeUnknown: false });
      else fallback(new Error(`taskkill exited (${signal ?? code})`), signal ?? code ?? "error");
    });
    timer = setTimeout(() => {
      try { killer.kill("SIGKILL"); } catch {}
      killer.unref?.();
      fallback(new Error("taskkill timed out"), "timeout");
    }, windowsTerminationTimeoutMs);
    timer.unref?.();
  });
}
