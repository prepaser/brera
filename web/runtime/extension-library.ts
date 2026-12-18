import { decodeNativePayload, encodeNativePayload } from "./native-payload.js";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { parseExtensionManifest, type ExtensionManifest } from "./extension-manifest.js";
import { MAX_ARCHIVE_BYTES, readExtensionZip, type ZipFile } from "./extension-zip.js";
import { normalizePath } from "./provider-paths.js";
import { fileReadLimit } from "./provider-http.js";
import { READ_ONLY_CAPABILITIES, type FileProvider, type ProviderEntry } from "./provider-types.js";

const DATABASE = "brera-extension-library";
const STORE = "packages";

interface InstalledPackage {
  readonly id: string;
  readonly files: readonly ZipFile[];
}

async function database(): Promise<IDBDatabase> {
  return openIdbDatabase(DATABASE, {
    version: 1,
    upgrade: ({ database }) => { database.createObjectStore(STORE); },
  });
}

function packageFiles(files: readonly ZipFile[]): ZipFile[] {
  const root = files.find((file) => file.path.toLowerCase() === "extension.json");
  if (root) return [...files];
  const manifests = files.filter((file) => /^[^/]+\/extension\.json$/i.test(file.path));
  if (manifests.length !== 1) throw new Error("ZIP must contain one extension.json at its root or inside one folder");
  const prefix = manifests[0]!.path.slice(0, manifests[0]!.path.indexOf("/") + 1);
  if (files.some((file) => !file.path.startsWith(prefix))) throw new Error("ZIP contains files outside the extension folder");
  return files.map(({ path, data }) => ({ path: path.slice(prefix.length), data }));
}

async function readPackage(file: Blob) {
  const files = packageFiles(await readExtensionZip(file));
  const entry = files.find(({ path }) => path === "extension.json");
  if (!entry) throw new Error("ZIP must contain a lowercase extension.json");
  if (entry.data.size > fileReadLimit("extension.json")) throw new Error("extension.json exceeds byte limit");
  const text = new TextDecoder("utf-8", { fatal: true }).decode(await entry.data.arrayBuffer());
  const manifest = parseExtensionManifest(text, { includeDisabledDetails: true });
  if (!manifest.enabled) parseExtensionManifest(text, { enabled: true });
  return { files, manifest };
}

function nativeLibrary() {
  if (!globalThis.__BRERA_DESKTOP__) return null;
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const list = globalThis.breraDesktopListExtensions;
  const read = globalThis.breraDesktopReadExtension;
  const install = globalThis.breraDesktopInstallExtension;
  const remove = globalThis.breraDesktopRemoveExtension;
  if (!nonce || !list || !read || !install || !remove) throw new Error("Desktop extension library is unavailable");
  return { nonce, list, read, install, remove };
}

export async function installExtensionZip(file: File): Promise<ExtensionManifest> {
  const { files, manifest } = await readPackage(file);
  const native = nativeLibrary();
  if (native) {
    const archive = await encodeNativePayload(new Uint8Array(await file.arrayBuffer()));
    await native.install(manifest.id.toLowerCase(), archive, native.nonce);
    return manifest;
  }
  const db = await database();
  try {
    await runIdbTransaction(db, STORE, "readwrite", (store) =>
      store.add({ id: manifest.id, files } satisfies InstalledPackage, manifest.id.toLowerCase()));
  } catch (error) {
    if (error instanceof DOMException && error.name === "ConstraintError") {
      throw new Error(`Extension ${manifest.id} is already installed`, { cause: error });
    }
    throw error;
  } finally {
    db.close();
  }
  return manifest;
}

export async function removeInstalledExtension(id: string): Promise<void> {
  const native = nativeLibrary();
  if (native) return native.remove(id.toLowerCase(), native.nonce);
  const db = await database();
  try {
    await runIdbTransaction(db, STORE, "readwrite", (store) => store.delete(id.toLowerCase()));
  } finally {
    db.close();
  }
}

async function readInstalledPackages(): Promise<InstalledPackage[]> {
  const native = nativeLibrary();
  if (native) {
    const packages: InstalledPackage[] = [];
    for (const id of await native.list(native.nonce)) {
      const data = await decodeNativePayload(await native.read(id, native.nonce), MAX_ARCHIVE_BYTES, "extension ZIP");
      const { files, manifest } = await readPackage(new Blob([data]));
      if (manifest.id.toLowerCase() !== id) throw new Error(`Installed package ${id} has an inconsistent ID`);
      packages.push({ id: manifest.id, files });
    }
    return packages;
  }
  const db = await database();
  let packages: InstalledPackage[];
  try {
    packages = await runIdbTransaction<InstalledPackage[]>(db, STORE, "readonly", (store) => store.getAll()) ?? [];
  } finally {
    db.close();
  }
  return packages;
}

export async function extensionLibrary(): Promise<FileProvider> {
  const packages = await readInstalledPackages();
  const files = new Map<string, Blob>();
  const listings = new Map<string, Map<string, ProviderEntry>>();
  const add = (path: string, directory: boolean): void => {
    const slash = path.lastIndexOf("/");
    const parent = slash < 0 ? "" : path.slice(0, slash);
    const entries = listings.get(parent) ?? new Map();
    entries.set(path, { path, directory });
    listings.set(parent, entries);
  };
  for (const pkg of packages) {
    add(pkg.id, true);
    for (const file of pkg.files) {
      const path = `${pkg.id}/${file.path}`;
      files.set(path, file.data);
      let slash = path.indexOf("/");
      while (slash >= 0) {
        add(path.slice(0, slash), true);
        slash = path.indexOf("/", slash + 1);
      }
      add(path, false);
    }
  }
  const readOnly = async (): Promise<never> => { throw new Error("Extension library is read-only"); };
  return {
    kind: "local",
    identity: "extension-library",
    writable: false,
    capabilities: READ_ONLY_CAPABILITIES,
    async list(path, signal) {
      signal?.throwIfAborted();
      const key = normalizePath(path, true);
      return [...(listings.get(key)?.values() ?? [])].sort((a, b) => a.path.localeCompare(b.path));
    },
    async readFile(path, signal) {
      signal?.throwIfAborted();
      const data = files.get(normalizePath(path));
      if (!data) return null;
      if (data.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
      const result = new Uint8Array(await data.arrayBuffer());
      signal?.throwIfAborted();
      return result;
    },
    writeFile: readOnly,
    deleteFile: readOnly,
  };
}
