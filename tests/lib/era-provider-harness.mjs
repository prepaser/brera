import {
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  realpath,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { basename, dirname, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { createHash, randomUUID } from "node:crypto";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export const DEFAULT_WEBDAV_URL = "https://brera-provider.invalid/game/";

export async function createFileSystemAccessHarness(options = {}) {
  const backend = await createBackend(options);
  return createHarnessResult(backend, createNodeDirectory(backend));
}

export const createChromiumFileSystemHarness = createFileSystemAccessHarness;

export async function installLocalPicker(page, options = {}) {
  const backend = await createBackend(options);
  const rpcName = `__breraFsa_${randomUUID().replaceAll("-", "")}`;
  await page.exposeFunction(rpcName, (request) => backend.rpc(request));
  const install = ({ name, rootName }) => {
      const call = (request) => globalThis[name](request);
      const error = (value) => {
        const exception = new DOMException(value.message, value.name);
        return exception;
      };
      const decode = (value) => {
        const binary = atob(value);
        const bytes = new Uint8Array(binary.length);
        for (let index = 0; index < binary.length; index += 1) {
          bytes[index] = binary.charCodeAt(index);
        }
        return bytes;
      };
      const encode = (value) => {
        const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
        let binary = "";
        for (let index = 0; index < bytes.length; index += 0x8000) {
          binary += String.fromCharCode(...bytes.subarray(index, index + 0x8000));
        }
        return btoa(binary);
      };
      const check = async (request) => {
        const response = await call(request);
        if (response?.error) throw error(response.error);
        return response;
      };
      const directory = (path, name) => ({
        kind: "directory",
        name,
        async getDirectoryHandle(child, options = {}) {
          const next = path ? `${path}/${child}` : child;
          const result = await check({
            op: "stat",
            path: next,
            kind: "directory",
            create: Boolean(options.create),
          });
          if (!result.exists && !options.create) {
            throw new DOMException(`${child} not found`, "NotFoundError");
          }
          return directory(next, child);
        },
        async getFileHandle(child, options = {}) {
          const next = path ? `${path}/${child}` : child;
          const result = await check({
            op: "stat",
            path: next,
            kind: "file",
            create: Boolean(options.create),
          });
          if (!result.exists && !options.create) {
            throw new DOMException(`${child} not found`, "NotFoundError");
          }
          return file(next, child);
        },
        async *entries() {
          const result = await check({ op: "list", path });
          for (const entry of result.entries) {
            yield [entry.name, entry.directory ? directory(entry.path, entry.name) : file(entry.path, entry.name)];
          }
        },
        async removeEntry(child, options = {}) {
          const next = path ? `${path}/${child}` : child;
          await check({ op: "delete", path: next, recursive: Boolean(options.recursive) });
        },
      });
      const file = (path, name) => ({
        kind: "file",
        name,
        async getFile() {
          const result = await check({ op: "read", path });
          const blob = new Blob([decode(result.data)]);
          Object.defineProperty(blob, "name", { value: name });
          Object.defineProperty(blob, "lastModified", { value: result.mtime });
          return blob;
        },
        async createWritable(options = {}) {
          const result = options.keepExistingData === true
            ? await check({ op: "read", path })
            : null;
          let data = result?.exists ? decode(result.data) : new Uint8Array();
          let position = 0;
          let closed = false;
          const ensureOpen = () => {
            if (closed) throw new TypeError("writable is closed");
          };
          const replace = (next) => {
            data = next;
            position = Math.min(position, data.length);
          };
          const resize = (size) => {
            const next = new Uint8Array(size);
            next.set(data.subarray(0, Math.min(data.length, size)));
            replace(next);
          };
          return {
            async write(value) {
              ensureOpen();
              if (value && typeof value === "object" && "type" in value) {
                if (value.type === "write") {
                  if (value.position !== undefined) position = value.position;
                  value = value.data;
                } else if (value.type === "seek") {
                  position = value.position;
                  return;
                } else if (value.type === "truncate") {
                  resize(value.size);
                  return;
                }
              }
              const chunk = typeof value === "string" ? new TextEncoder().encode(value) : new Uint8Array(await new Blob([value]).arrayBuffer());
              const end = position + chunk.length;
              const next = new Uint8Array(Math.max(data.length, end));
              next.set(data);
              next.set(chunk, position);
              replace(next);
              position = end;
            },
            async seek(next) {
              ensureOpen();
              position = next;
            },
            async truncate(size) {
              ensureOpen();
              resize(size);
            },
            async close() {
              ensureOpen();
              closed = true;
              await check({ op: "write", path, data: encode(data) });
            },
            async abort() {
              closed = true;
            },
          };
        },
      });
      globalThis.showDirectoryPicker = async () => directory("", rootName);
      globalThis.__BRERA_TEST_DIRECTORY__ = directory("", rootName);
  };
  const args = { name: rpcName, rootName: backend.rootName };
  await page.addInitScript(install, args);
  if (await page.evaluate(() => document.readyState !== "loading").catch(() => false)) {
    await page.evaluate(install, args);
  }
  return createHarnessResult(backend, null, async () => {
    await page.evaluate(({ rpcName }) => {
      delete globalThis.showDirectoryPicker;
      delete globalThis.__BRERA_TEST_DIRECTORY__;
      delete globalThis[rpcName];
    }, { rpcName }).catch(() => undefined);
    if (typeof page.removeExposedFunction === "function") await page.removeExposedFunction(rpcName);
    await backend.dispose();
  });
}

export const installChromiumFileSystemHarness = installLocalPicker;

export async function installWebDavRoute(page, options = {}) {
  const backend = await createBackend(options);
  const base = new URL(options.url ?? DEFAULT_WEBDAV_URL);
  if (!base.pathname.endsWith("/")) base.pathname += "/";
  const pattern = new RegExp(`^${escapeRegExp(base.origin + base.pathname)}`);
  let mutationTail = Promise.resolve();
  const withMutation = async (operation) => {
    const previous = mutationTail;
    let release;
    mutationTail = new Promise((resolve) => { release = resolve; });
    await previous;
    try {
      return await operation();
    } finally {
      release();
    }
  };
  const handler = async (route) => {
    const request = route.request();
    const headers = corsHeaders();
    let status = 500;
    try {
      const path = backend.pathFromUrl(request.url(), base);
      if (path === null) {
        status = 403;
        await route.fulfill({ status, headers, body: "forbidden" });
        backend.auditRequest(request, path, status, 0);
        return;
      }
      if (request.method() === "OPTIONS") {
        status = 204;
        await route.fulfill({ status, headers });
      } else if (request.method() === "PROPFIND") {
        const depth = await request.headerValue("depth") ?? "1";
        const entries = await backend.davEntries(path, depth === "0");
        status = 207;
        await route.fulfill({
          status,
          headers: { ...headers, "content-type": "application/xml; charset=utf-8" },
          body: davXml(entries, base),
        });
      } else if (request.method() === "GET" || request.method() === "HEAD") {
        const result = await backend.read(path);
        if (!result.exists) {
          status = 404;
          await route.fulfill({ status, headers, body: "not found" });
        } else if (result.directory) {
          status = 200;
          await route.fulfill({
            status,
            headers: { ...headers, "content-type": "text/html; charset=utf-8" },
            body: directoryHtml(result.entries),
          });
        } else {
          const etag = entityTag(result.data);
          status = 200;
          await route.fulfill({
            status,
            headers: { ...headers, "content-type": contentType(path), etag },
            body: request.method() === "HEAD" ? undefined : Buffer.from(result.data),
          });
        }
      } else if (request.method() === "PUT") {
        await withMutation(async () => {
          const data = request.postDataBuffer() ?? Buffer.alloc(0);
          const ifMatch = await request.headerValue("if-match");
          const ifNoneMatch = await request.headerValue("if-none-match");
          const current = ifMatch ? await backend.read(path) : null;
          if (
            (ifMatch && (!current.exists || current.directory || entityTag(current.data) !== ifMatch)) ||
            (ifNoneMatch === "*" && await backend.lookup(path))
          ) {
            status = 412;
            await route.fulfill({ status, headers });
          } else {
            await backend.write(path, new Uint8Array(data));
            status = 204;
            await route.fulfill({ status, headers: { ...headers, etag: entityTag(data) } });
          }
        });
      } else if (request.method() === "MKCOL") {
        await withMutation(async () => {
          const created = await backend.mkdir(path);
          status = created ? 201 : 405;
          await route.fulfill({ status, headers });
        });
      } else if (request.method() === "MOVE") {
        await withMutation(async () => {
          const destination = await request.headerValue("destination");
          const destinationPath = destination ? backend.pathFromUrl(destination, base) : null;
          if (destinationPath === null) {
            status = 403;
            await route.fulfill({ status, headers, body: "forbidden destination" });
          } else {
            const moved = await backend.move(
              path,
              destinationPath,
              await request.headerValue("overwrite") !== "F",
              await request.headerValue("if-match"),
            );
            status = moved ? 201 : 412;
            await route.fulfill({
              status,
              headers: moved
                ? { ...headers, etag: entityTag((await backend.read(destinationPath)).data) }
                : headers,
            });
          }
        });
      } else if (request.method() === "DELETE") {
        await withMutation(async () => {
          const ifMatch = await request.headerValue("if-match");
          const current = ifMatch ? await backend.read(path) : null;
          if (ifMatch && (!current.exists || current.directory || entityTag(current.data) !== ifMatch)) {
            status = 412;
            await route.fulfill({ status, headers });
          } else {
            const removed = await backend.delete(path, true);
            status = removed ? 204 : 404;
            await route.fulfill({ status, headers });
          }
        });
      } else {
        status = 405;
        await route.fulfill({ status, headers, body: "method not allowed" });
      }
      backend.auditRequest(request, path, status, request.postDataBuffer()?.byteLength ?? 0);
    } catch (error) {
      status = error?.code === "ENOENT" ? 404 : 500;
      await route.fulfill({ status, headers, body: String(error?.message ?? error) });
      backend.auditRequest(request, null, status, 0, String(error?.message ?? error));
    }
  };
  const router = page.context();
  await router.route(pattern, handler);
  return createHarnessResult(backend, null, async () => {
    await router.unroute(pattern, handler);
    await backend.dispose();
  }, { url: base.href, pattern });
}

export const installEraRoute = installWebDavRoute;
export const createWebDavHarness = installWebDavRoute;

async function createBackend(options) {
  const projectPath = await realpath(resolve(options.projectPath ?? "."));
  const projectStat = await stat(projectPath);
  if (!projectStat.isDirectory()) throw new Error(`projectPath is not a directory: ${projectPath}`);
  const overlayMode = options.overlay ?? options.writeOverlay ?? "memory";
  if (overlayMode !== "memory" && overlayMode !== "tmp") {
    throw new Error(`unsupported write overlay: ${overlayMode}`);
  }
  const overlayPath = overlayMode === "tmp"
    ? await mkdtemp(join(options.tmpRoot ?? tmpdir(), "brera-era-provider-"))
    : null;
  if (overlayPath && isWithin(projectPath, await realpath(dirname(overlayPath)))) {
    await rm(overlayPath, { recursive: true, force: true });
    throw new Error("write overlay must not be inside projectPath");
  }
  return new Backend(projectPath, overlayMode, overlayPath, options.rootName, options.maskSourceSaves);
}

class Backend {
  constructor(projectPath, overlayMode, overlayPath, rootName, maskSourceSaves = false) {
    this.projectPath = projectPath;
    this.overlayMode = overlayMode;
    this.overlayPath = overlayPath;
    this.rootName = rootName ?? basename(projectPath);
    this.maskSourceSaves = maskSourceSaves;
    this.files = new Map();
    this.directories = new Set();
    this.deleted = new Set();
    this.audit = { reads: [], lists: [], writes: [], deletes: [], bytesRead: 0, bytesWritten: 0, requests: [] };
  }

  snapshot() {
    const value = JSON.parse(JSON.stringify(this.audit));
    return {
      ...value,
      counts: {
        reads: value.reads.length,
        lists: value.lists.length,
        writes: value.writes.length,
        deletes: value.deletes.length,
        requests: value.requests.length,
      },
      readCount: value.reads.length,
      listCount: value.lists.length,
      writeCount: value.writes.length,
      deleteCount: value.deletes.length,
      requestCount: value.requests.length,
    };
  }

  auditRequest(request, path, status, bytes, error) {
    this.audit.requests.push({ method: request.method(), url: request.url(), path, status, bytes, ...(error ? { error } : {}) });
  }

  async rpc(request) {
    try {
      if (request.op === "list") return { entries: await this.list(request.path) };
      if (request.op === "stat") return await this.statPath(request.path, request.kind, request.create);
      if (request.op === "read") {
        const result = await this.read(request.path);
        return result.data ? { ...result, data: Buffer.from(result.data).toString("base64") } : result;
      }
      if (request.op === "write") { await this.write(request.path, fromBase64(request.data)); return { ok: true }; }
      if (request.op === "delete") {
        if (!(await this.delete(request.path, request.recursive))) throw notFound(request.path);
        return { ok: true };
      }
      throw new Error(`unknown provider operation: ${request.op}`);
    } catch (error) {
      return { error: { name: error.name ?? "Error", message: error.message ?? String(error) } };
    }
  }

  pathFromUrl(value, base) {
    const url = new URL(value);
    if (url.origin !== base.origin || !url.pathname.startsWith(base.pathname)) return null;
    let encoded = url.pathname.slice(base.pathname.length);
    try { encoded = decodeURIComponent(encoded); } catch { return null; }
    try { return safePath(encoded, true); } catch { return null; }
  }

  async list(path) {
    const normalized = safePath(path, true);
    if (this.isDeleted(normalized)) {
      this.audit.lists.push({ path: normalized });
      return [];
    }
    const entries = new Map();
    for (const entry of await this.readDirectory(normalized)) {
      if (!this.sourceMasked(entry.path)) entries.set(entry.name, entry);
    }
    for (const entry of await this.readOverlayDirectory(normalized)) entries.set(entry.name, entry);
    for (const [filePath, data] of this.files) {
      if (parent(filePath) === normalized) entries.set(nameOf(filePath), { name: nameOf(filePath), path: filePath, directory: false, bytes: data.length });
      for (const directory of parents(filePath)) {
        if (parent(directory) === normalized) entries.set(nameOf(directory), { name: nameOf(directory), path: directory, directory: true });
      }
    }
    for (const directory of this.directories) {
      if (parent(directory) === normalized) entries.set(nameOf(directory), { name: nameOf(directory), path: directory, directory: true });
    }
    for (const hidden of this.deleted) {
      if (parent(hidden) === normalized) entries.delete(nameOf(hidden));
    }
    this.audit.lists.push({ path: normalized });
    return [...entries.values()].sort((a, b) => Number(b.directory) - Number(a.directory) || a.name.localeCompare(b.name));
  }

  async lookup(path) {
    if (this.isDeleted(path)) return null;
    const memory = this.files.get(path);
    if (memory) return { directory: false, memory, source: "overlay", mtime: Date.now() };
    if (!path || this.directories.has(path)) return { directory: true };
    if (this.overlayMode === "tmp") {
      const entry = await diskEntry(this.overlayFile(path), "overlay");
      if (entry) return entry;
    }
    if (this.sourceMasked(path)) return null;
    return diskEntry(await containedPath(this.projectPath, path), "project");
  }

  async read(path) {
    const normalized = safePath(path, true);
    const entry = await this.lookup(normalized);
    if (!entry) return { exists: false };
    if (entry.directory) return { exists: true, directory: true, entries: await this.list(normalized) };
    const data = entry.memory ? entry.memory.slice() : new Uint8Array(await readFile(entry.filePath));
    this.audit.reads.push({ path: normalized, bytes: data.length, source: entry.source });
    this.audit.bytesRead += data.length;
    return { exists: true, directory: false, data, mtime: entry.mtime };
  }

  async write(path, data) {
    const normalized = safePath(path);
    await this.ensureOverlayPath(normalized);
    this.clearDeletedAncestors(normalized);
    const copy = new Uint8Array(data);
    if (this.overlayMode === "memory") this.files.set(normalized, copy);
    else await writeFile(this.overlayFile(normalized), copy);
    this.audit.writes.push({ path: normalized, bytes: copy.length, overlay: this.overlayMode });
    this.audit.bytesWritten += copy.length;
  }

  async move(source, destination, overwrite, ifMatch) {
    const current = await this.read(source);
    if (!current.exists || current.directory) throw Object.assign(new Error("not found"), { code: "ENOENT" });
    if (ifMatch && ifMatch !== entityTag(current.data)) return false;
    const target = await this.lookup(safePath(destination));
    if (target && !overwrite) return false;
    if (target) await this.delete(destination, true);
    await this.write(destination, current.data);
    await this.delete(source, true);
    return true;
  }

  async mkdir(path) {
    const normalized = safePath(path, true);
    if (!normalized) return false;
    if (await this.lookup(normalized)) return false;
    await this.ensureOverlayPath(normalized);
    this.directories.add(normalized);
    if (this.overlayMode === "tmp") await mkdir(this.overlayFile(normalized), { recursive: true });
    return true;
  }

  async delete(path, recursive = false) {
    const normalized = safePath(path);
    const current = await this.lookup(normalized);
    if (!current) return false;
    if (current.directory && !recursive && (await this.list(normalized)).length) throw new Error("directory is not empty");
    const targets = [normalized, ...[...this.files.keys()].filter((value) => value.startsWith(`${normalized}/`)), ...[...this.directories].filter((value) => value.startsWith(`${normalized}/`))];
    for (const target of targets) {
      this.deleted.add(target);
      this.files.delete(target);
      this.directories.delete(target);
      if (this.overlayMode === "tmp") await rm(this.overlayFile(target), { recursive: true, force: true });
    }
    this.audit.deletes.push({ path: normalized, recursive: Boolean(recursive) });
    return true;
  }

  async statPath(path, kind, create) {
    const normalized = safePath(path, true);
    const entry = await this.lookup(normalized);
    if (entry) return { exists: kind === (entry.directory ? "directory" : "file") };
    if (!create) return { exists: false };
    if (kind === "directory") {
      await this.mkdir(normalized);
      return { exists: true };
    }
    return { exists: false };
  }

  async davEntries(path, selfOnly) {
    const normalized = safePath(path, true);
    const current = await this.lookup(normalized);
    if (!current) throw Object.assign(new Error("not found"), { code: "ENOENT" });
    const entries = [{ path: normalized, directory: current.directory }];
    if (!selfOnly && current.directory) entries.push(...(await this.list(normalized)).map(({ path: child, directory }) => ({ path: child, directory })));
    return entries;
  }

  async readDirectory(path) {
    const directory = await containedPath(this.projectPath, path);
    if (!(await diskEntry(directory, "project"))?.directory) return [];
    const entries = [];
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      const child = path ? `${path}/${entry.name}` : entry.name;
      if (entry.isDirectory()) entries.push({ name: entry.name, path: child, directory: true });
      else if (entry.isFile()) entries.push({ name: entry.name, path: child, directory: false });
    }
    return entries;
  }

  async readOverlayDirectory(path) {
    if (this.overlayMode !== "tmp") return [];
    const directory = this.overlayFile(path);
    try {
      const entries = [];
      for (const entry of await readdir(directory, { withFileTypes: true })) {
        const child = path ? `${path}/${entry.name}` : entry.name;
        if (entry.isDirectory()) entries.push({ name: entry.name, path: child, directory: true });
        else if (entry.isFile()) entries.push({ name: entry.name, path: child, directory: false });
      }
      return entries;
    } catch (error) {
      if (error.code === "ENOENT") return [];
      throw error;
    }
  }

  async ensureOverlayPath(path) {
    const parentPath = dirnamePath(path);
    this.clearDeletedAncestors(path);
    if (this.overlayMode === "tmp") await mkdir(this.overlayFile(parentPath), { recursive: true });
    for (const directory of parents(path)) this.directories.add(directory);
  }

  isDeleted(path) {
    return [...this.deleted].some((hidden) => path === hidden || path.startsWith(`${hidden}/`));
  }

  sourceMasked(path) {
    return this.maskSourceSaves && isSavePath(path);
  }

  clearDeletedAncestors(path) {
    for (const hidden of this.deleted) {
      if (path === hidden || path.startsWith(`${hidden}/`)) this.deleted.delete(hidden);
    }
  }

  overlayFile(path) {
    return join(this.overlayPath, ...path ? path.split("/") : []);
  }

  async dispose() {
    if (this.overlayPath) await rm(this.overlayPath, { recursive: true, force: true });
  }
}

function createNodeDirectory(backend) {
  const directory = (path, name) => ({
    kind: "directory",
    name,
    async getDirectoryHandle(child, options = {}) {
      const next = path ? `${path}/${child}` : child;
      const result = await backend.statPath(next, "directory", Boolean(options.create));
      if (!result.exists) throw notFound(child);
      return directory(next, child);
    },
    async getFileHandle(child, options = {}) {
      const next = path ? `${path}/${child}` : child;
      const result = await backend.statPath(next, "file", Boolean(options.create));
      if (!result.exists && !options.create) throw notFound(child);
      return file(next, child);
    },
    async *entries() {
      for (const entry of await backend.list(path)) yield [entry.name, entry.directory ? directory(entry.path, entry.name) : file(entry.path, entry.name)];
    },
    async removeEntry(child, options = {}) {
      await backend.delete(path ? `${path}/${child}` : child, Boolean(options.recursive));
    },
  });
  const file = (path, name) => ({
    kind: "file",
    name,
    async getFile() {
      const result = await backend.read(path);
      if (!result.exists || result.directory) throw notFound(name);
      return makeFile(name, result.data, result.mtime);
    },
    async createWritable(options = {}) {
      const result = options.keepExistingData === true
        ? await backend.read(path)
        : null;
      let data = result?.exists ? result.data : new Uint8Array();
      let position = 0;
      let closed = false;
      const ensureOpen = () => { if (closed) throw new TypeError("writable is closed"); };
      const replace = (next) => { data = next; position = Math.min(position, data.length); };
      const resize = (size) => {
        const next = new Uint8Array(size);
        next.set(data.subarray(0, Math.min(data.length, size)));
        replace(next);
      };
      return {
        async write(value) {
          ensureOpen();
          if (value && typeof value === "object" && "type" in value) {
            if (value.type === "write") { if (value.position !== undefined) position = value.position; value = value.data; }
            else if (value.type === "seek") return void (position = value.position);
            else if (value.type === "truncate") return resize(value.size);
          }
          const chunk = await toBytes(value);
          const next = new Uint8Array(Math.max(data.length, position + chunk.length));
          next.set(data); next.set(chunk, position); data = next; position += chunk.length;
        },
        async seek(next) { ensureOpen(); position = next; },
        async truncate(size) { ensureOpen(); resize(size); },
        async close() { ensureOpen(); closed = true; await backend.write(path, data); },
        async abort() { closed = true; },
      };
    },
  });
  return directory("", backend.rootName);
}

function createHarnessResult(backend, directory, dispose = async () => backend.dispose(), extra = {}) {
  return {
    ...extra,
    projectPath: backend.projectPath,
    overlayPath: backend.overlayPath,
    overlay: backend.overlayMode,
    directory,
    audit: backend.audit,
    stats: () => backend.snapshot(),
    async dispose() { await dispose(); },
    async cleanup() { await dispose(); },
  };
}

function makeFile(name, data, mtime = Date.now()) {
  const bytes = new Uint8Array(data);
  return {
    name,
    size: bytes.length,
    type: "application/octet-stream",
    lastModified: mtime,
    async arrayBuffer() { return bytes.slice().buffer; },
    async text() { return textDecoder.decode(bytes); },
    stream() { return new Blob([bytes]).stream(); },
  };
}

function safePath(value, allowEmpty = false) {
  if (typeof value !== "string") throw new TypeError("provider path must be a string");
  const normalized = value.replaceAll("\\", "/").replace(/^\/+|\/+$/g, "");
  const parts = normalized.split("/").filter(Boolean);
  if ((!allowEmpty && parts.length === 0) || parts.some((part) => part === "." || part === ".." || part.includes("\0"))) {
    throw Object.assign(new Error(`unsafe provider path: ${value}`), { code: "ESECURITY" });
  }
  return parts.join("/");
}

function isSavePath(path) {
  return /(?:^|\/)sav(?:\/|$)/i.test(path)
    || /(?:^|\/)(?:global|save\d+)\.(?:sav|dat|esav|rsav)(?:\.gz)?$/i.test(path);
}

async function diskEntry(filePath, source) {
  try {
    const info = await lstat(filePath);
    if (info.isDirectory()) return { directory: true };
    if (info.isFile()) return { directory: false, filePath, source, mtime: info.mtimeMs };
    return null;
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
}

async function containedPath(root, path) {
  const candidate = resolve(root, ...path ? path.split("/") : []);
  if (!isWithin(root, candidate)) throw Object.assign(new Error(`path escapes provider root: ${path}`), { code: "ESECURITY" });
  return candidate;
}

function isWithin(root, candidate) {
  const value = relative(resolve(root), resolve(candidate));
  return value === "" || (value !== ".." && !value.startsWith(`..${sep}`) && !value.startsWith("/"));
}

function parents(path) {
  const parts = path.split("/");
  const result = [];
  for (let index = 1; index < parts.length; index += 1) result.push(parts.slice(0, index).join("/"));
  return result;
}

function parent(path) { return dirnamePath(path); }
function dirnamePath(path) { const index = path.lastIndexOf("/"); return index < 0 ? "" : path.slice(0, index); }
function nameOf(path) { return path.slice(path.lastIndexOf("/") + 1); }

function notFound(name) {
  return typeof DOMException === "function"
    ? new DOMException(`${name} not found`, "NotFoundError")
    : Object.assign(new Error(`${name} not found`), { name: "NotFoundError" });
}

function fromBase64(value) {
  const binary = Buffer.from(value, "base64");
  return new Uint8Array(binary);
}

async function toBytes(value) {
  if (typeof value === "string") return textEncoder.encode(value);
  if (value instanceof Uint8Array) return value.slice();
  if (value instanceof ArrayBuffer) return new Uint8Array(value.slice(0));
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
  }
  if (value && typeof value.arrayBuffer === "function") return new Uint8Array(await value.arrayBuffer());
  throw new TypeError("unsupported writable data");
}

function corsHeaders() {
  return {
    "access-control-allow-origin": "*",
    "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND, MKCOL, PUT, MOVE, DELETE",
    "access-control-allow-headers": "Depth, Content-Type, Destination, Overwrite, If-Match, If-None-Match",
    "access-control-expose-headers": "DAV, Allow, ETag",
    dav: "1",
  };
}

function davXml(entries, base) {
  const body = entries.map(({ path, directory }) => {
    const href = new URL(path ? path.split("/").map(encodeURIComponent).join("/") : "", base).href;
    return `<d:response><d:href>${xmlEscape(href)}</d:href><d:propstat><d:prop><d:resourcetype>${directory ? "<d:collection/>" : ""}</d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>`;
  }).join("");
  return `<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">${body}</d:multistatus>`;
}

function directoryHtml(entries) {
  return entries.map(({ path, name, directory }) => `<a href="${encodeURIComponentPath(path)}${directory ? "/" : ""}">${xmlEscape(name)}</a>`).join("");
}

function encodeURIComponentPath(path) { return path.split("/").map(encodeURIComponent).join("/"); }
function xmlEscape(value) { return String(value).replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&apos;"); }

function contentType(path) {
  if (/\.json$/i.test(path)) return "application/json";
  if (/\.(?:html?|xml)$/i.test(path)) return "text/html; charset=utf-8";
  if (/\.(?:png|webp|gif|bmp|jpg|jpeg)$/i.test(path)) return "image/*";
  return "application/octet-stream";
}

function entityTag(data) {
  return `"${createHash("sha256").update(Buffer.from(data)).digest("hex")}"`;
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
