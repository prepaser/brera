export interface UpdateCheckHost {
  online: boolean;
  fetchText(url: string, signal?: AbortSignal): Promise<string>;
  confirm(message: string): boolean;
  open(url: string): boolean;
}

export const MAX_UPDATE_RESPONSE_BYTES = 64 * 1024;

export async function updateCheck(
  url: string,
  currentVersion: string,
  host: UpdateCheckHost = browserUpdateCheckHost(),
  signal?: AbortSignal,
): Promise<number> {
  signal?.throwIfAborted();
  if (!host.online) return 5;
  if (!url) return 3;
  try {
    const text = await host.fetchText(url, signal);
    signal?.throwIfAborted();
    if (text.length > MAX_UPDATE_RESPONSE_BYTES) return 3;
    const [version = "", link = ""] = text
      .replaceAll("\r\n", "\n")
      .replaceAll("\r", "\n")
      .split("\n");
    if (!version || !link) return 3;
    if (version === currentVersion) return 0;
    signal?.throwIfAborted();
    if (!host.confirm(`A new version (${version}) is available.\n${link}`)) return 1;
    signal?.throwIfAborted();
    return host.open(link) ? 2 : 3;
  } catch {
    signal?.throwIfAborted();
    return 3;
  }
}

function browserUpdateCheckHost(): UpdateCheckHost {
  return {
    online: navigator.onLine,
    async fetchText(url, signal) {
      const response = await fetch(url, signal ? { signal } : undefined);
      if (!response.ok) throw new Error(`update request failed: HTTP ${response.status}`);
      return readUpdateResponse(response);
    },
    confirm: (message) => globalThis.confirm(message),
    open(url) {
      const link = document.createElement("a");
      link.href = url;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      link.click();
      return true;
    },
  };
}

export async function readUpdateResponse(
  response: Response,
  limit = MAX_UPDATE_RESPONSE_BYTES,
): Promise<string> {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > limit) {
    await response.body?.cancel().catch(() => undefined);
    throw new Error("update response exceeds size limit");
  }
  if (!response.body) return "";
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const chunks: string[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > limit) {
        await reader.cancel().catch(() => undefined);
        throw new Error("update response exceeds size limit");
      }
      chunks.push(decoder.decode(value, { stream: true }));
    }
    chunks.push(decoder.decode());
    return chunks.join("");
  } finally {
    reader.releaseLock();
  }
}
