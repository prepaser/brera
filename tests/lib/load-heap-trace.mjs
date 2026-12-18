export function createWorkerHeapTrace() {
  const metric = () => ({ last: null, peak: 0, lastAt: null, peakAt: null });
  return {
    samples: 0,
    activeWorkers: 0,
    dropped: 0,
    errors: 0,
    usedSize: metric(),
    totalSize: metric(),
    embedderHeapUsedSize: metric(),
    backingStorageSize: metric(),
  };
}

export function recordWorkerHeapSample(trace, heap) {
  const metrics = [
    ["usedSize", heap.usedSize],
    ["totalSize", heap.totalSize],
    ["embedderHeapUsedSize", heap.embedderHeapUsedSize],
    ["backingStorageSize", heap.backingStorageSize],
  ];
  const at = performance.now();
  let recorded = false;
  for (const [name, raw] of metrics) {
    if (typeof raw !== "number" || !Number.isSafeInteger(raw) || raw < 0) continue;
    const value = raw;
    recorded = true;
    const metric = trace[name];
    metric.last = value;
    metric.lastAt = at;
    if (value > metric.peak) {
      metric.peak = value;
      metric.peakAt = at;
    }
  }
  if (recorded) trace.samples += 1;
}

export async function installWorkerHeapTrace(page, trace) {
  const cdp = await page.context().newCDPSession(page);
  const targets = new Map();
  const pending = new Map();
  let nextId = 1;
  let disposed = false;
  let mainInFlight = false;
  const maxWorkers = 8;
  const requestTimeoutMs = 3_000;

  const onAttached = ({ sessionId, targetInfo }) => {
    if (disposed || !["worker", "shared_worker"].includes(targetInfo?.type)) return;
    if (targets.size >= maxWorkers) {
      trace.workerJsHeap.dropped += 1;
      return;
    }
    targets.set(sessionId, { inFlight: null });
    trace.workerJsHeap.activeWorkers = targets.size;
  };
  const onDetached = ({ sessionId }) => {
    const target = targets.get(sessionId);
    if (!target) return;
    if (target.inFlight !== null) pending.delete(target.inFlight);
    targets.delete(sessionId);
    trace.workerJsHeap.activeWorkers = targets.size;
  };
  const onMessage = ({ sessionId, message }) => {
    let payload;
    try {
      payload = JSON.parse(message);
    } catch {
      trace.workerJsHeap.errors += 1;
      return;
    }
    if (!Number.isSafeInteger(payload.id)) return;
    const request = pending.get(payload.id);
    if (!request || request.sessionId !== sessionId) return;
    pending.delete(payload.id);
    const target = targets.get(sessionId);
    if (target?.inFlight === payload.id) target.inFlight = null;
    if (payload.error) {
      trace.workerJsHeap.errors += 1;
      return;
    }
    if (payload.result && typeof payload.result === "object") {
      recordWorkerHeapSample(trace.workerJsHeap, payload.result);
    }
  };
  cdp.on("Target.attachedToTarget", onAttached);
  cdp.on("Target.detachedFromTarget", onDetached);
  cdp.on("Target.receivedMessageFromTarget", onMessage);
  try {
    await cdp.send("Target.setAutoAttach", {
      autoAttach: true,
      waitForDebuggerOnStart: false,
      flatten: false,
    });
  } catch (error) {
    cdp.off("Target.attachedToTarget", onAttached);
    cdp.off("Target.detachedFromTarget", onDetached);
    cdp.off("Target.receivedMessageFromTarget", onMessage);
    await cdp.detach().catch(() => {});
    throw error;
  }

  const timer = setInterval(() => {
    if (disposed || !trace.active) return;
    if (!mainInFlight) {
      mainInFlight = true;
      void cdp.send("Runtime.getHeapUsage").then((heap) => {
        if (!disposed && trace.active) recordWorkerHeapSample(trace.mainJsHeap, heap);
      }).catch(() => {
        if (!disposed && trace.active) trace.mainJsHeap.errors += 1;
      }).finally(() => { mainInFlight = false; });
    }
    const now = performance.now();
    for (const [sessionId, target] of targets) {
      if (target.inFlight !== null) {
        const request = pending.get(target.inFlight);
        if (request && now - request.startedAt <= requestTimeoutMs) continue;
        pending.delete(target.inFlight);
        target.inFlight = null;
        trace.workerJsHeap.dropped += 1;
      }
      if (pending.size >= maxWorkers) break;
      const id = nextId++;
      target.inFlight = id;
      pending.set(id, { sessionId, startedAt: now });
      void cdp.send("Target.sendMessageToTarget", {
        sessionId,
        message: JSON.stringify({ id, method: "Runtime.getHeapUsage" }),
      }).catch(() => {
        if (pending.delete(id)) trace.workerJsHeap.errors += 1;
        if (target.inFlight === id) target.inFlight = null;
      });
    }
  }, 1_000);
  timer.unref();

  return {
    async dispose() {
      if (disposed) return;
      disposed = true;
      clearInterval(timer);
      pending.clear();
      targets.clear();
      trace.workerJsHeap.activeWorkers = 0;
      try {
        await cdp.send("Target.setAutoAttach", {
          autoAttach: false,
          waitForDebuggerOnStart: false,
          flatten: false,
        });
      } catch {
        // The page may already have closed or crashed.
      }
      cdp.off("Target.attachedToTarget", onAttached);
      cdp.off("Target.detachedFromTarget", onDetached);
      cdp.off("Target.receivedMessageFromTarget", onMessage);
      await cdp.detach().catch(() => {});
    },
  };
}
