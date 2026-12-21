import { decodeNativePayload, encodeNativePayload } from "./native-payload.js";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { parseExtensionManifest, type ExtensionManifest } from "./extension-manifest.js";
import { MAX_ARCHIVE_BYTES, readExtensionZip, type ZipFile } from "./extension-zip.js";
import { normalizePath } from "./provider-paths.js";
import { digestBytes } from "./provider-digest.js";
import { fileReadLimit } from "./provider-policy.js";
import { READ_ONLY_CAPABILITIES, type FileProvider, type ProviderEntry } from "./provider-types.js";

const DATABASE = "brera-extension-library";
const STORE = "packages";

interface InstalledPackage {
  readonly id: string;
  readonly files: readonly ZipFile[];
}

export interface DamagedExtension { readonly key: string; readonly id?: string; readonly error: string }
const damagedLibraries = new WeakMap<FileProvider, readonly DamagedExtension[]>();

export function damagedExtensions(provider: FileProvider): readonly DamagedExtension[] {
  return damagedLibraries.get(provider) ?? [];
}

export async function damagedExtensionFor(provider: FileProvider, id: string): Promise<DamagedExtension | undefined> {
  const entries = damagedExtensions(provider);
  const direct = entries.find(item => item.id?.toLowerCase() === id.toLowerCase());
  if (direct || !entries.some(item => !item.id)) return direct;
  const key = await digestBytes(new TextEncoder().encode(id.toLowerCase()));
  return entries.find(item => !item.id && item.key === key);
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
  return { files, manifest: await packageManifest(files) };
}

async function packageManifest(files: readonly ZipFile[]) {
  const entry = files.find(({ path }) => path === "extension.json");
  if (!entry) throw new Error("ZIP must contain a lowercase extension.json");
  if (entry.data.size > fileReadLimit("extension.json")) throw new Error("extension.json exceeds byte limit");
  const text = new TextDecoder("utf-8", { fatal: true }).decode(await entry.data.arrayBuffer());
  const manifest = parseExtensionManifest(text, { includeDisabledDetails: true });
  if (!manifest.enabled) parseExtensionManifest(text, { enabled: true });
  return manifest;
}

function nativeLibrary() {
  if (!globalThis.__BRERA_DESKTOP__) return null;
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const list = globalThis.breraDesktopListExtensions;
  const read = globalThis.breraDesktopReadExtension;
  const install = globalThis.breraDesktopInstallExtension;
  const remove = globalThis.breraDesktopRemoveExtension;
  const removeDamaged = globalThis.breraDesktopRemoveDamagedExtension;
  if (!nonce || !list || !read || !install || !remove || !removeDamaged) throw new Error("Desktop extension library is unavailable");
  return { nonce, list, read, install, remove, removeDamaged };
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

export async function removeDamagedExtension(entry: DamagedExtension): Promise<void> {
  const native = nativeLibrary();
  if (native && !entry.id) return native.removeDamaged(entry.key, native.nonce);
  return removeInstalledExtension(entry.id ?? entry.key);
}

async function readInstalledPackages(selected?: readonly string[]): Promise<{ packages: InstalledPackage[]; damaged: DamagedExtension[] }> {
  const native = nativeLibrary();
  const filter = selected && new Set(selected.map(id => id.toLowerCase()));
  const packages: InstalledPackage[] = [];
  const damaged: DamagedExtension[] = [];
  if (native) {
    for (const item of await native.list(native.nonce)) {
      const id = item.id;
      if (!id) {
        if (!filter) damaged.push({ key: item.key, error: item.error ?? "Invalid extension archive header" });
        continue;
      }
      if (filter && !filter.has(id.toLowerCase())) continue;
      try {
        const data = await decodeNativePayload(await native.read(id, native.nonce), MAX_ARCHIVE_BYTES, "extension ZIP");
        const { files, manifest } = await readPackage(new Blob([data]));
        if (manifest.id.toLowerCase() !== id) throw new Error(`Installed package ${id} has an inconsistent ID`);
        packages.push({ id: manifest.id, files });
      } catch (error) {
        damaged.push({ key: item.key, id, error: error instanceof Error ? error.message : String(error) });
      }
    }
    return { packages, damaged };
  }
  const db = await database();
  try {
    const keys = await runIdbTransaction<IDBValidKey[]>(db, STORE, "readonly", store => store.getAllKeys()) ?? [];
    for (const key of keys) {
      if (typeof key !== "string") throw new Error("Invalid extension library key");
      if (filter && !filter.has(key.toLowerCase())) continue;
      try {
        const pkg = await runIdbTransaction<InstalledPackage>(db, STORE, "readonly", store => store.get(key));
        if (!pkg) throw new Error("Installed package is missing");
        const manifest = await packageManifest(pkg.files);
        if (manifest.id.toLowerCase() !== key || pkg.id !== manifest.id) throw new Error("Installed package has an inconsistent ID");
        packages.push(pkg);
      } catch (error) {
        damaged.push({ key, id: key, error: error instanceof Error ? error.message : String(error) });
      }
    }
  } finally {
    db.close();
  }
  return { packages, damaged };
}

export async function extensionLibrary(selected?: readonly string[]): Promise<FileProvider> {
  const { packages, damaged } = await readInstalledPackages(selected);
  if (selected) {
    const present = new Set(packages.map(pkg => pkg.id.toLowerCase()));
    const missing = selected.find(id => !present.has(id.toLowerCase()));
    if (missing) throw new Error(`Installed extension ${missing} is missing or damaged. Review the installed selection.`);
  }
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
  const provider: FileProvider = {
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
  damagedLibraries.set(provider, damaged);
  return provider;
}
