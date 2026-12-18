type PageErrorReason = "changed" | "expired" | "retired";

export function createDesktopPage(onRotate: () => void, onError: (error: unknown) => void) {
  let id = globalThis.__BRERA_DESKTOP_PAGE_ID__ ?? crypto.randomUUID();
  const documentPrefix = id.slice(0, id.indexOf(":") + 1);
  if (globalThis.__BRERA_DESKTOP__ === true) globalThis.__BRERA_DESKTOP_PAGE_ID__ = id;
  let pageEpoch = 0;
  let pendingReady: Promise<void> | null = null;
  let timer: number | null = null;
  let heartbeatEpoch = 0;
  let activeHeartbeat: {
    readonly generation: number;
    readonly pageId: string;
    readonly pageGeneration: number;
    readonly nonce: string;
    readonly heartbeat: NonNullable<typeof globalThis.breraDesktopHeartbeat>;
    inFlight: boolean;
    queued: boolean;
  } | null = null;
  const HEARTBEAT_MS = 60_000;

  async function ensure(): Promise<void> {
    if (globalThis.__BRERA_DESKTOP__ !== true) return;
    if (!pendingReady) {
      const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
      const begin = globalThis.breraDesktopBeginPage;
      const heartbeat = globalThis.breraDesktopHeartbeat;
      if (!nonce || !begin || !heartbeat) throw new Error("Desktop page bridge is unavailable");
      const generation = ++heartbeatEpoch;
      const pageId = id;
      const pageGeneration = pageEpoch;
      const assertCurrent = () => {
        if (generation !== heartbeatEpoch || pageGeneration !== pageEpoch) {
          throw new DOMException("Desktop page session changed", "AbortError");
        }
      };
      const ready = (async () => {
        await begin(pageId, nonce);
        assertCurrent();
        try {
          await heartbeat(pageId, nonce);
        } catch (error) {
          assertCurrent();
          if (isPageError(error, "changed") || isPageError(error, "expired")) throw error;
        }
        assertCurrent();
        startHeartbeat(generation, pageId, pageGeneration, nonce, heartbeat);
      })();
      let guarded: Promise<void>;
      guarded = ready.catch((error) => {
        if (pendingReady === guarded && generation === heartbeatEpoch) {
          stop();
          if (isPageError(error, "retired") || isPageError(error, "expired")) {
            rotate();
            return ensure();
          }
        }
        throw error;
      });
      pendingReady = guarded;
    }
    await pendingReady;
  }

  function startHeartbeat(
    generation: number,
    pageId: string,
    pageGeneration: number,
    nonce: string,
    heartbeat: NonNullable<typeof globalThis.breraDesktopHeartbeat>,
  ): void {
    if (generation !== heartbeatEpoch || pageGeneration !== pageEpoch) return;
    if (timer !== null) clearInterval(timer);
    activeHeartbeat = {
      generation,
      pageId,
      pageGeneration,
      nonce,
      heartbeat,
      inFlight: false,
      queued: false,
    };
    timer = window.setInterval(queue, HEARTBEAT_MS);
  }

  function queue(): void {
    const session = activeHeartbeat;
    if (!session || session.generation !== heartbeatEpoch || session.pageGeneration !== pageEpoch) return;
    if (session.inFlight) {
      session.queued = true;
      return;
    }
    session.inFlight = true;
    void session.heartbeat(session.pageId, session.nonce).catch((error) => {
      if (activeHeartbeat !== session || session.generation !== heartbeatEpoch)
        return;
      if (isPageError(error, "expired")) {
        stop();
        rotate();
        void ensure().catch(onError);
      } else if (isPageError(error, "changed")) stop();
    }).finally(() => {
      if (activeHeartbeat !== session || session.generation !== heartbeatEpoch)
        return;
      session.inFlight = false;
      if (!session.queued) return;
      session.queued = false;
      queue();
    });
  }

  function isPageError(error: unknown, reason: PageErrorReason): boolean {
    const message = error instanceof Error ? error.message : String(error);
    return message.includes(`BRERA_DESKTOP_PAGE_${reason.toUpperCase()}`);
  }

  function rotate(): void {
    id = documentPrefix + crypto.randomUUID();
    pageEpoch += 1;
    globalThis.__BRERA_DESKTOP_PAGE_ID__ = id;
    onRotate();
  }

  function stop(): void {
    heartbeatEpoch += 1;
    if (timer !== null) clearInterval(timer);
    timer = null;
    activeHeartbeat = null;
    pendingReady = null;
  }

  return {
    get id() { return id; },
    get generation() { return pageEpoch; },
    ensure,
    stop,
    queue,
  };
}
