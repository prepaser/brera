import { openAsBlob } from "node:fs";
import { lstat, readdir, realpath, stat } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { build } from "esbuild";

const targets = ["browser-loose", "http-index", "http-pack"];
const usage = `Usage: node tools/check-project-admission.mjs <project> [--target ${targets.join("|")}]`;

try {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: { target: { type: "string", default: "browser-loose" }, help: { type: "boolean" } },
  });
  if (values.help) {
    console.log(usage);
  } else {
    if (positionals.length !== 1 || !targets.includes(values.target)) throw new Error(usage);
    const result = await check(await realpath(positionals[0]), values.target);
    console.log(JSON.stringify(result));
  }
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}

async function check(root, target) {
  if (!(await stat(root)).isDirectory()) throw new Error("Project must be a directory");
  const { outputFiles: [module] } = await build({
    stdin: {
      contents: 'export { scanProviderBundle } from "./web/runtime/project-scan.ts"; export { LocalFileProvider } from "./web/runtime/provider-local.ts"; export { MAX_PROJECT_ARTIFACT_BYTES, parseProjectIndex, parseProjectPack } from "./web/runtime/provider-project.ts";',
      resolveDir: fileURLToPath(new URL("..", import.meta.url)),
    },
    bundle: true,
    format: "esm",
    platform: "node",
    write: false,
  });
  const { scanProviderBundle, LocalFileProvider, MAX_PROJECT_ARTIFACT_BYTES, parseProjectIndex, parseProjectPack } =
    await import(`data:text/javascript;base64,${Buffer.from(module.contents).toString("base64")}`);
  const directory = directoryHandle(root);
  const local = new LocalFileProvider(directory);
  const artifact = async (name) => {
    const file = await (await directory.getFileHandle(name)).getFile();
    if (file.size > MAX_PROJECT_ARTIFACT_BYTES) throw new Error(`${name} exceeds artifact byte limit`);
    return new Uint8Array(await file.arrayBuffer());
  };
  const provider = target === "browser-loose" ? local : {
    kind: "http",
    readFile: local.readFile.bind(local),
    ...(target === "http-pack" ? {
      loadProjectFiles: async () => parseProjectPack(await artifact(".brera-project.msgpack")),
    } : {
      listProjectFiles: async () => parseProjectIndex(await artifact(".brera-project.json")),
    }),
  };
  const bundle = await scanProviderBundle(provider);
  if (!bundle.sources.length) throw new Error("No ERB or ERH sources found");
  return { target, sources: bundle.sources.length, dataFiles: bundle.dataFiles.length, hotkey: Boolean(bundle.hotkeySource) };
}

function directoryHandle(path, name = "") {
  return {
    kind: "directory",
    name,
    async getDirectoryHandle(child) {
      return directoryHandle(await childPath(path, child, "directory"), child);
    },
    async getFileHandle(child) {
      return fileHandle(await childPath(path, child, "file"), child);
    },
    async *entries() {
      for (const entry of await readdir(path, { withFileTypes: true })) {
        const full = join(path, entry.name);
        if (entry.isDirectory()) yield [entry.name, directoryHandle(full, entry.name)];
        if (entry.isFile()) yield [entry.name, fileHandle(full, entry.name)];
      }
    },
  };
}

function fileHandle(path, name) {
  return { kind: "file", name, getFile: () => openAsBlob(path) };
}

async function childPath(parent, name, kind) {
  if (name === "" || name === "." || name === ".." || /[/\\]/u.test(name)) throw new Error(`Invalid project entry ${name}`);
  const path = join(parent, name);
  const entry = await lstat(path).catch((error) => {
    if (error.code === "ENOENT" || error.code === "ENOTDIR") return null;
    throw error;
  });
  if (!(kind === "file" ? entry?.isFile() : entry?.isDirectory())) {
    throw new DOMException(`Project ${kind} is unavailable: ${name}`, "NotFoundError");
  }
  return path;
}
