import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmod, link, mkdir, open, readFile, readdir, rename, rm, stat, symlink, writeFile } from "node:fs/promises";
import { randomUUID } from "node:crypto";
import { hostname } from "node:os";
import { join, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

import { decode, encode } from "@msgpack/msgpack";
import { build } from "esbuild";
import { runCaptured, runCommand } from "./lib/process.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";
import { portableProcessStartTime, processScope } from "../tools/process-files.mjs";

const root = await makeWorkspaceTemp("brera-project-index-");
const policyLoader = resolve("tools/project-index-scan-policy.mjs");
try {
  const parserPath = join(root, "provider-project.mjs");
  await build({
    entryPoints: ["web/runtime/provider-project.ts"],
    bundle: true,
    format: "esm",
    platform: "node",
    outfile: parserPath,
  });
  const { parseProjectIndex, parseProjectPack, filterScopedProjectPaths, filterScopedProjectFiles } = await import(pathToFileURL(parserPath));
  const invalidUtf8Index = Buffer.concat([
    Buffer.from('{"version":1,"files":["ERB/MAIN'),
    Buffer.of(0xff),
    Buffer.from('.ERB"]}'),
  ]);
  assert.throws(() => parseProjectIndex(invalidUtf8Index), /invalid \.brera-project\.json/);
  for (const path of ["/ERB/MAIN.ERB", "ERB//MAIN.ERB", "ERB/MAIN.ERB/"]) {
    assert.throws(() => parseProjectIndex(encoder(JSON.stringify({ version: 1, files: [path] }))), /normalized project-relative path/);
    assert.throws(() => parseProjectPack(encode({ version: 1, files: [{ path, data: Uint8Array.of(1) }] })), /normalized project-relative path/);
  }
  assert.throws(() => parseProjectIndex(encoder(JSON.stringify({ version: 1, files: ["MAIN.ERB", "MAIN.ERB"] }))), /duplicate project artifact path/);
  assert.throws(() => parseProjectPack(encode({ version: 1, files: [
    { path: "MAIN.ERB", data: Uint8Array.of(1) },
    { path: "MAIN.ERB", data: Uint8Array.of(2) },
  ] })), /duplicate project artifact path/);
  for (const prefix of ["ERB/", `ERB/${"x".repeat(230)}/`]) {
    const path = `${prefix}VALID.ERB`;
    const packed = Buffer.from(encode({ version: 1, files: [{ path, data: Uint8Array.of(1) }] }));
    const offset = packed.indexOf(Buffer.from(path));
    assert.ok(offset >= 0);
    packed[offset + prefix.length + 1] = 0xff;
    assert.throws(() => parseProjectPack(packed), /invalid \.brera-project\.msgpack/);
  }
  assert.throws(() => parseProjectPack(encode({ version: 1, files: [{ path: Uint8Array.of(65), data: Uint8Array.of(1) }] })), /invalid \.brera-project\.msgpack/);
  assert.throws(() => parseProjectPack(encode({ version: 1, files: [{ path: "MAIN.ERB", data: "text" }] })), /invalid \.brera-project\.msgpack/);
  assert.deepEqual(
    parseProjectIndex(encoder(JSON.stringify({ version: 1, files: ["ERB/MAIN�.ERB"] }))),
    ["ERB/MAIN�.ERB"],
  );
  const equivalentPaths = ["game/ERB/e\u0301.ERB", "game/ERB/é.ERB"];
  assert.equal(equivalentPaths[0].localeCompare(equivalentPaths[1]), 0);
  const indexOrder = parseProjectIndex(encoder(JSON.stringify({ version: 1, files: equivalentPaths })));
  const packedOrder = parseProjectPack(encode({ version: 1, files: equivalentPaths.map((path) => ({ path, data: new Uint8Array([1]) })) }));
  assert.throws(
    () => parseProjectIndex(encoder(JSON.stringify({ version: 1, files: ["ERB\\MAIN.ERB"] }))),
    /backslashes are not supported.*regenerate/,
  );
  assert.throws(
    () => parseProjectPack(encode({ version: 1, files: [{ path: "ERB\\MAIN.ERB", data: new Uint8Array([1]) }] })),
    /backslashes are not supported.*regenerate/,
  );
  assert.deepEqual(indexOrder, equivalentPaths);
  assert.deepEqual(packedOrder.map(({ path }) => path), equivalentPaths);
  assert.deepEqual(filterScopedProjectPaths(indexOrder, "game"), equivalentPaths.map((path) => path.slice(5)));
  assert.deepEqual(filterScopedProjectFiles(packedOrder, "game").map(({ path }) => path), equivalentPaths.map((path) => path.slice(5)));
  await Promise.all(
    ["ERB", "CSV", "debug", "resources", "sav"].map((path) =>
      mkdir(join(root, path), { recursive: true }),
    ),
  );
  await Promise.all([
    writeFile(join(root, "ERB/MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n"),
    writeFile(join(root, "ERB/LARGE.ERB"), Buffer.alloc(2 * 1024 * 1024, 0x41)),
    writeFile(join(root, "CSV/GAMEBASE.CSV"), "Code:fixture\n"),
    writeFile(join(root, "CSV/default.config"), "Search subfolders:YES\n"),
    writeFile(join(root, "CSV/fixed.config"), "Ignore case:NO\n"),
    writeFile(join(root, "ROOT.ERH"), "#DIM ROOT\n"),
    writeFile(join(root, "debug/debug.config"), "Debug window width:1234\n"),
    writeFile(join(root, "debug/IGNORED.ERB"), "@IGNORED\n"),
    writeFile(join(root, "resources/IGNORED.CSV"), "ignored\n"),
    writeFile(join(root, "resources/image.png"), new Uint8Array([1, 2, 3])),
    writeFile(join(root, "sav/IGNORED.ERB"), "@IGNORED\n"),
  ]);

  await runCommand("node", ["tools/gen-http-project-index.mjs", root], { cwd: resolve(".") });
  const index = JSON.parse(
    await readFile(join(root, ".brera-project.json"), "utf8"),
  );
  assert.deepEqual(index, {
    version: 1,
    files: ["ROOT.ERH", "CSV/GAMEBASE.CSV", "CSV/default.config", "CSV/fixed.config", "ERB/LARGE.ERB", "ERB/MAIN.ERB", "debug/debug.config"],
  });

  const pack = decode(await readFile(join(root, ".brera-project.msgpack")));
  assert.equal(pack.version, 1);
  assert.deepEqual(
    pack.files.map(({ path }) => path),
    index.files,
  );
  assert.deepEqual(
    parseProjectIndex(await readFile(join(root, ".brera-project.json"))).sort(),
    [...index.files].sort(),
  );
  assert.deepEqual(
    parseProjectPack(await readFile(join(root, ".brera-project.msgpack"))).map(({ path }) => path).sort(),
    [...index.files].sort(),
  );
  assert.equal(pack.files.find(({ path }) => path === "ERB/LARGE.ERB").data.length, 2 * 1024 * 1024);
  assert.equal(
    new TextDecoder().decode(pack.files.find(({ path }) => path === "ERB/MAIN.ERB").data),
    "@SYSTEM_TITLE\nRETURN\n",
  );

  const ordinalRoot = join(root, "ordinal-root");
  await mkdir(join(ordinalRoot, "ERB"), { recursive: true });
  await Promise.all([
    writeFile(join(ordinalRoot, "Z.ERB"), "@Z\nRETURN\n"),
    writeFile(join(ordinalRoot, "A.ERB"), "@A\nRETURN\n"),
    writeFile(join(ordinalRoot, "ERB/\uE000.ERB"), "@BMP\nRETURN\n"),
    writeFile(join(ordinalRoot, "ERB/\u{10000}.ERB"), "@SUPPLEMENTARY\nRETURN\n"),
  ]);
  await runCommand("node", ["tools/gen-http-project-index.mjs", ordinalRoot], { cwd: resolve(".") });
  const ordinalIndex = JSON.parse(await readFile(join(ordinalRoot, ".brera-project.json"), "utf8"));
  assert.deepEqual(ordinalIndex.files, ["A.ERB", "Z.ERB", "ERB/\u{10000}.ERB", "ERB/\uE000.ERB"]);
  const ordinalPack = decode(await readFile(join(ordinalRoot, ".brera-project.msgpack")));
  assert.deepEqual(ordinalPack.files.map(({ path }) => path), ordinalIndex.files);

  const emptyStandardRoot = join(root, "empty-standard-root");
  await Promise.all([
    mkdir(emptyStandardRoot, { recursive: true }),
    mkdir(join(emptyStandardRoot, "CSV"), { recursive: true }),
    mkdir(join(emptyStandardRoot, "CsV"), { recursive: true }),
    mkdir(join(emptyStandardRoot, "backup"), { recursive: true }),
  ]);
  await Promise.all([
    writeFile(join(emptyStandardRoot, "emuera.config"), "Search subfolders:YES\n"),
    writeFile(join(emptyStandardRoot, "ROOT.ERB"), "@SYSTEM_TITLE\n"),
    writeFile(join(emptyStandardRoot, "backup/OLD.ERB"), "@SYSTEM_TITLE\n"),
  ]);
  await runCommand("node", ["tools/gen-http-project-index.mjs", emptyStandardRoot], { cwd: resolve(".") });
  const emptyStandardExpected = { version: 1, files: ["ROOT.ERB", "emuera.config"] };
  assert.deepEqual(
    JSON.parse(await readFile(join(emptyStandardRoot, ".brera-project.json"), "utf8")),
    emptyStandardExpected,
  );
  assert.deepEqual(
    parseProjectIndex(await readFile(join(emptyStandardRoot, ".brera-project.json"))).sort(),
    [...emptyStandardExpected.files].sort(),
  );
  assert.deepEqual(
    parseProjectPack(await readFile(join(emptyStandardRoot, ".brera-project.msgpack"))).map(({ path }) => path).sort(),
    [...emptyStandardExpected.files].sort(),
  );

  const splitConfigRoot = join(root, "split-config");
  await Promise.all(["CSV", "csv", "CsV", "ERB/archive"].map((path) => mkdir(join(splitConfigRoot, path), { recursive: true })));
  const splitEntries = await readdir(splitConfigRoot);
  if (["CSV", "csv", "CsV"].every((path) => splitEntries.includes(path))) {
    await Promise.all([
      writeFile(join(splitConfigRoot, "emuera.config"), "Search subfolders:NO\n"),
      writeFile(join(splitConfigRoot, "CSV/_fixed.config"), "Search subfolders:YES\n"),
      writeFile(join(splitConfigRoot, "csv/ABL.csv"), "fixture\n"),
      writeFile(join(splitConfigRoot, "ERB/archive/MAIN.ERB"), "@MAIN\n"),
    ]);
    for (const path of ["ERB/archive/default.config", "CSV/fixed.config"]) {
      const file = await open(join(splitConfigRoot, path), "w");
      await file.truncate(65 * 1024 * 1024);
      await file.close();
    }
    await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", splitConfigRoot]);
    const files = parseProjectIndex(await readFile(join(splitConfigRoot, ".brera-project.json")));
    assert.ok(files.includes("ERB/archive/MAIN.ERB"));
    assert.ok(files.includes("CSV/_fixed.config"));
    assert.ok(files.includes("csv/ABL.csv"));
    assert.ok(!files.includes("ERB/archive/default.config"));
    assert.ok(!files.includes("CSV/fixed.config"));
    assert.deepEqual(parseProjectPack(await readFile(join(splitConfigRoot, ".brera-project.msgpack"))).map(({ path }) => path), files);
  }

  const nonstandardRoot = join(root, "nonstandard");
  const excluded = join(nonstandardRoot, "archive");
  await mkdir(excluded, { recursive: true });
  await writeFile(join(nonstandardRoot, "MAIN.ERB"), "@MAIN\nRETURN\n");
  const config = join(nonstandardRoot, "emuera.config");
  await writeFile(config, "Search subfolders:NO\n");
  const excludedFile = join(excluded, "OLD.ERB");
  const sparse = await open(excludedFile, "w");
  try { await sparse.truncate(65 * 1024 * 1024); }
  finally { await sparse.close(); }
  if (process.platform !== "win32") await chmod(excluded, 0);
  try {
    await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", nonstandardRoot]);
  } finally {
    if (process.platform !== "win32") await chmod(excluded, 0o700);
  }
  const nonstandardIndex = join(nonstandardRoot, ".brera-project.json");
  const nonstandardPack = join(nonstandardRoot, ".brera-project.msgpack");
  assert.deepEqual(parseProjectIndex(await readFile(nonstandardIndex)), ["MAIN.ERB", "emuera.config"]);
  assert.deepEqual(parseProjectPack(await readFile(nonstandardPack)).map(({ path }) => path), ["MAIN.ERB", "emuera.config"]);
  await writeFile(config, "SearchSubdirectory:YES\n");
  await writeFile(excludedFile, "@OLD\nRETURN\n");
  await mkdir(join(nonstandardRoot, "ExTeNsIoNs", "mod", "ERB"), { recursive: true });
  await writeFile(join(nonstandardRoot, "ExTeNsIoNs", "mod", "ERB", "PATCH.ERB"), "@PATCH\nRETURN\n");
  await mkdir(join(nonstandardRoot, "nested", "extensions"), { recursive: true });
  await writeFile(join(nonstandardRoot, "nested", "extensions", "KEEP.ERB"), "@KEEP\nRETURN\n");
  await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", nonstandardRoot]);
  assert.deepEqual(parseProjectIndex(await readFile(nonstandardIndex)), ["MAIN.ERB", "emuera.config", "archive/OLD.ERB", "nested/extensions/KEEP.ERB"]);
  assert.deepEqual(parseProjectPack(await readFile(nonstandardPack)).map(({ path }) => path), ["MAIN.ERB", "emuera.config", "archive/OLD.ERB", "nested/extensions/KEEP.ERB"]);

  if (process.platform === "linux") {
    const filename = "test-\uFFFD.ERB";
    await writeFile(join(nonstandardRoot, filename), "@OK\nRETURN\n");
    await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", nonstandardRoot]);
    const goodIndex = await readFile(nonstandardIndex);
    const goodPack = await readFile(nonstandardPack);
    assert.ok(parseProjectIndex(goodIndex).includes(filename));
    await writeFile(Buffer.concat([Buffer.from(`${nonstandardRoot}${sep}test-`), Buffer.from([0xff]), Buffer.from(".ERB")]), "@OTHER\nRETURN\n");
    const rejected = await runCaptured(process.execPath, ["tools/gen-http-project-index.mjs", nonstandardRoot]);
    assert.notEqual(rejected.code, 0);
    assert.match(rejected.stderr, /project source name is not valid UTF-8/);
    assert.deepEqual(await readFile(nonstandardIndex), goodIndex);
    assert.deepEqual(await readFile(nonstandardPack), goodPack);
  }

  const linkRoot = join(root, "linked-source");
  await Promise.all([mkdir(join(linkRoot, "ERB"), { recursive: true }), mkdir(join(linkRoot, "raw"), { recursive: true })]);
  await writeFile(join(linkRoot, "raw/MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n");
  let linksSupported = true;
  try {
    await symlink("../raw/MAIN.ERB", join(linkRoot, "ERB/MAIN.ERB"));
  } catch (error) {
    if (process.platform !== "win32" || !["EPERM", "EACCES"].includes(error.code)) throw error;
    linksSupported = false;
  }
  if (linksSupported) {
    await writeFile(join(linkRoot, ".brera-project.json"), "previous index");
    await writeFile(join(linkRoot, ".brera-project.msgpack"), "previous pack");
    const result = await runCaptured("node", ["tools/gen-http-project-index.mjs", linkRoot], { cwd: resolve(".") });
    assert.notEqual(result.code, 0);
    assert.match(result.stderr, /project source is a symbolic link: ERB\/MAIN\.ERB/);
    assert.equal(await readFile(join(linkRoot, ".brera-project.json"), "utf8"), "previous index");
    assert.equal(await readFile(join(linkRoot, ".brera-project.msgpack"), "utf8"), "previous pack");

    const raceRoot = join(root, "source-replacement");
    const raceSource = join(raceRoot, "ERB/MAIN.ERB");
    const alternate = join(raceRoot, "alternate");
    const outside = join(root, "outside.erb");
    const preload = join(root, "replace-source.cjs");
    const readMarker = join(root, "outside-read");
    await mkdir(join(raceRoot, "ERB"), { recursive: true });
    await writeFile(raceSource, "@SYSTEM_TITLE\nPRINTL original\nRETURN\n");
    if (process.platform !== "win32") {
      await mkdir(alternate);
      await link(raceSource, join(alternate, "MAIN.ERB"));
    }
    await writeFile(outside, "@SYSTEM_TITLE\nPRINTL outside\nRETURN\n");
    await runCommand("node", ["tools/gen-http-project-index.mjs", raceRoot], { cwd: resolve(".") });
    const oldIndex = await readFile(join(raceRoot, ".brera-project.json"));
    const oldPack = await readFile(join(raceRoot, ".brera-project.msgpack"));
    await writeFile(preload, `
      const fs = require("node:fs");
      const { syncBuiltinESMExports } = require("node:module");
      const original = fs.promises.open;
      const originalLstat = fs.promises.lstat;
      let opens = 0;
      let switched = false;
      const replace = async (path) => {
        switched = true;
        await fs.promises.rename(path, path + ".before-replacement");
        await fs.promises.symlink(process.env.BRERA_TEST_OUTSIDE, path);
      };
      fs.promises.lstat = async (path, ...args) => {
        const info = await originalLstat(path, ...args);
        if (!switched && path === process.env.BRERA_TEST_SOURCE && process.env.BRERA_TEST_OPEN === "scan") await replace(path);
        return info;
      };
      fs.promises.open = async (path, ...args) => {
        if (path === process.env.BRERA_TEST_SOURCE && ++opens === Number(process.env.BRERA_TEST_OPEN)) {
          await replace(path);
        }
        if (!switched && path === process.env.BRERA_TEST_SOURCE && process.env.BRERA_TEST_OPEN === "parent") {
          switched = true;
          await fs.promises.rename(process.env.BRERA_TEST_PARENT, process.env.BRERA_TEST_PARENT + ".before-replacement");
          await fs.promises.symlink(process.env.BRERA_TEST_ALTERNATE, process.env.BRERA_TEST_PARENT, "dir");
        }
        const handle = await original(path, ...args);
        if (path !== process.env.BRERA_TEST_SOURCE) return handle;
        return new Proxy(handle, { get(target, key) {
          if (key === "read") return (...readArgs) => {
            if (switched) fs.writeFileSync(process.env.BRERA_TEST_READ_MARKER, "read");
            return target.read(...readArgs);
          };
          const value = target[key];
          return typeof value === "function" ? value.bind(target) : value;
        } });
      };
      syncBuiltinESMExports();
    `);
    const phases = process.platform === "win32" ? ["scan", 1, 2, 3] : ["scan", 1, 2, 3, "parent"];
    for (const phase of phases) {
      const result = await runCaptured(process.execPath, ["--require", preload, "tools/gen-http-project-index.mjs", raceRoot], {
        cwd: resolve("."),
        env: { ...process.env, BRERA_TEST_SOURCE: raceSource, BRERA_TEST_OUTSIDE: outside, BRERA_TEST_PARENT: join(raceRoot, "ERB"), BRERA_TEST_ALTERNATE: alternate, BRERA_TEST_OPEN: String(phase), BRERA_TEST_READ_MARKER: readMarker },
      });
      assert.notEqual(result.code, 0, `source replacement during open ${phase} was published`);
      assert.match(result.stderr, /project file changed while packing/);
      await assert.rejects(readFile(readMarker), { code: "ENOENT" });
      assert.deepEqual(await readFile(join(raceRoot, ".brera-project.json")), oldIndex);
      assert.deepEqual(await readFile(join(raceRoot, ".brera-project.msgpack")), oldPack);
      if (phase === "parent") {
        await rm(join(raceRoot, "ERB"));
        await rename(join(raceRoot, "ERB.before-replacement"), join(raceRoot, "ERB"));
      } else {
        await rm(raceSource);
        await rename(`${raceSource}.before-replacement`, raceSource);
      }
    }
  }

  const standardNoRecursion = join(root, "standard-no-recursion");
  await mkdir(join(standardNoRecursion, "ERB/archive"), { recursive: true });
  await mkdir(join(standardNoRecursion, "CSV/deep"), { recursive: true });
  await writeFile(join(standardNoRecursion, "emuera.config"), "Search subfolders:NO\n");
  await writeFile(join(standardNoRecursion, "ERB/MAIN.ERB"), "@MAIN\nRETURN\n");
  await writeFile(join(standardNoRecursion, "ERB/archive/INDEX.ERD"), "index\n");
  await writeFile(join(standardNoRecursion, "CSV/deep/VarExtData.csv"), "name\n");
  const excludedArchive = await open(join(standardNoRecursion, "ERB/archive/OLD.ERB"), "w");
  await excludedArchive.truncate(65 * 1024 * 1024);
  await excludedArchive.close();
  await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", standardNoRecursion]);
  const standardIndex = parseProjectIndex(await readFile(join(standardNoRecursion, ".brera-project.json")));
  const standardPack = parseProjectPack(await readFile(join(standardNoRecursion, ".brera-project.msgpack")));
  assert.ok(!standardIndex.includes("ERB/archive/OLD.ERB"));
  assert.ok(standardIndex.includes("ERB/archive/INDEX.ERD"));
  assert.ok(standardIndex.includes("CSV/deep/VarExtData.csv"));
  assert.deepEqual(standardPack.map(({ path }) => path), standardIndex);
  if (process.platform !== "win32") {
    assert.equal((await stat(join(standardNoRecursion, ".brera-project.msgpack"))).mode & 0o777, (await stat(join(standardNoRecursion, ".brera-project.json"))).mode & 0o777);
    const stageDirectory = join(standardNoRecursion, ".brera-generator/.source-staging");
    const previousPack = await readFile(join(standardNoRecursion, ".brera-project.msgpack"));
    await chmod(stageDirectory, 0o755);
    try {
      const result = await runCaptured(process.execPath, ["tools/gen-http-project-index.mjs", standardNoRecursion]);
      assert.notEqual(result.code, 0);
      assert.match(result.stderr, /invalid source staging directory/);
      assert.deepEqual(await readFile(join(standardNoRecursion, ".brera-project.msgpack")), previousPack);
    } finally {
      await chmod(stageDirectory, 0o700);
    }
  }

  const shortRoot = join(root, "short-read");
  const shortSource = join(shortRoot, "ERB/MAIN.ERB");
  await mkdir(join(shortRoot, "ERB"), { recursive: true });
  const shortData = Buffer.alloc(192 * 1024);
  for (let offset = 0; offset < shortData.length; offset += 8192) shortData.fill(offset / 8192, offset, offset + 8192);
  await writeFile(shortSource, shortData);
  const shortGenerator = await build({
    entryPoints: ["tools/gen-http-project-index.mjs"],
    external: [policyLoader],
    bundle: true,
    write: false,
    format: "esm",
    platform: "node",
    plugins: [{
      name: "short-read-delayed-write",
      setup(api) {
        api.onLoad({ filter: /generator-output\.mjs$/ }, () => ({
          loader: "js",
          contents: 'import { copyFile, writeFile } from "node:fs/promises"; export async function publishGeneratedFiles(files) { for (const file of files) { if (file.sourcePath) await copyFile(file.sourcePath, file.path); else await writeFile(file.path, file.content); } }',
        }));
        api.onResolve({ filter: /^node:fs$/ }, (args) => args.importer.endsWith("gen-http-project-index.mjs") ? { path: "fs", namespace: "short-io" } : null);
        api.onResolve({ filter: /^node:fs\/promises$/ }, (args) => args.importer.endsWith("gen-http-project-index.mjs") ? { path: "fsp", namespace: "short-io" } : null);
        api.onLoad({ filter: /^fs$/, namespace: "short-io" }, () => ({
          loader: "js",
          contents: 'export * from "node:fs"; import { createWriteStream as original } from "node:fs"; export function createWriteStream(path, options) { const stream = original(path, options); const write = stream._write.bind(stream); stream._write = (chunk, encoding, callback) => setTimeout(() => write(chunk, encoding, callback), 2); return stream; }',
        }));
        api.onLoad({ filter: /^fsp$/, namespace: "short-io" }, () => ({
          loader: "js",
          contents: 'export * from "node:fs/promises"; import { open as original } from "node:fs/promises"; export async function open(path, ...args) { const handle = await original(path, ...args); return new Proxy(handle, { get(target, key) { if (key === "read") return (buffer, offset, length, position) => target.read(buffer, offset, Math.min(length, 8192), position); const value = target[key]; return typeof value === "function" ? value.bind(target) : value; } }); }',
        }));
      },
    }],
  });
  const shortResult = await runCaptured(process.execPath, ["--input-type=module", "-e", `process.argv[2]=${JSON.stringify(shortRoot)};\n${shortGenerator.outputFiles[0].text}`]);
  assert.equal(shortResult.code, 0, shortResult.stderr);
  const shortPack = decode(await readFile(join(shortRoot, ".brera-project.msgpack")));
  assert.deepEqual(Buffer.from(shortPack.files[0].data), shortData);

  if (process.platform !== "win32") {
    const interruptRoot = join(root, "interrupted");
    await mkdir(join(interruptRoot, "ERB"), { recursive: true });
    await writeFile(join(interruptRoot, "ERB/MAIN.ERB"), Buffer.alloc(128 * 1024, 0x41));
    const preload = join(root, "slow-pack.cjs");
    await writeFile(preload, 'const fs = require("node:fs"); const { syncBuiltinESMExports } = require("node:module"); const original = fs.createWriteStream; fs.createWriteStream = (...args) => { const stream = original(...args); const write = stream._write.bind(stream); stream._write = (chunk, encoding, callback) => write(chunk, encoding, (error) => setTimeout(() => callback(error), 100)); return stream; }; syncBuiltinESMExports();');
    const child = spawn(process.execPath, ["--require", preload, "tools/gen-http-project-index.mjs", interruptRoot], { cwd: resolve("."), stdio: ["ignore", "ignore", "pipe"] });
    let stderr = "";
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    const exited = new Promise((resolvePromise, reject) => {
      child.once("error", reject);
      child.once("exit", (code, signal) => resolvePromise({ code, signal }));
    });
    try {
      let staged = false;
      for (let attempt = 0; attempt < 600 && !staged && child.exitCode === null; attempt += 1) {
        staged = (await readdir(join(interruptRoot, ".brera-generator/.source-staging")).catch(() => [])).some((name) => name.startsWith(".brera-generator-source-") && name.endsWith(".tmp"));
        if (!staged) await new Promise((resolvePromise) => setTimeout(resolvePromise, 5));
      }
      assert.ok(staged, `pack was not staged before exit: ${stderr}`);
      assert.ok(child.kill("SIGINT"));
      let timer;
      const interrupted = await Promise.race([
        exited,
        new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("interrupted generator did not exit")), 5000); }),
      ]).finally(() => clearTimeout(timer));
      assert.equal(interrupted.code, 130, stderr);
      assert.equal(interrupted.signal, null);
      assert.deepEqual((await readdir(join(interruptRoot, ".brera-generator/.source-staging"))).filter((name) => name.startsWith(".brera-generator-source-")), []);
      await assert.rejects(readFile(join(interruptRoot, ".brera-project.msgpack")), { code: "ENOENT" });
    } finally {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      await exited;
    }

    const killedRoot = join(root, "killed-source-stage");
    await mkdir(join(killedRoot, "ERB"), { recursive: true });
    const stageDir = join(killedRoot, ".brera-generator/.source-staging");
    await mkdir(stageDir, { recursive: true, mode: 0o700 });
    await writeFile(join(killedRoot, "ERB/MAIN.ERB"), Buffer.alloc(3 * 1024 * 1024, 0x41));
    const unownedStage = join(stageDir, `.brera-generator-source-${randomUUID()}.tmp`);
    const liveStage = join(stageDir, `.brera-generator-source-${randomUUID()}.tmp`);
    await writeFile(unownedStage, "unowned");
    await writeFile(liveStage, "active");
    await writeFile(`${liveStage}.owner`, JSON.stringify({ pid: process.pid, startTime: await portableProcessStartTime(process.pid), scope: await processScope(), host: hostname(), platform: process.platform }));
    const killed = spawn(process.execPath, ["--require", preload, "tools/gen-http-project-index.mjs", killedRoot], { cwd: resolve("."), stdio: ["ignore", "ignore", "pipe"] });
    let killedStderr = "";
    killed.stderr.on("data", (chunk) => { killedStderr += chunk; });
    const killedExit = new Promise((resolvePromise, reject) => {
      killed.once("error", reject);
      killed.once("exit", (code, signal) => resolvePromise({ code, signal }));
    });
    try {
      let staged;
      for (let attempt = 0; attempt < 1_200 && !staged && killed.exitCode === null; attempt += 1) {
        for (const name of await readdir(stageDir)) {
          if (!name.startsWith(".brera-generator-source-") || !name.endsWith(".tmp") || join(stageDir, name) === liveStage || join(stageDir, name) === unownedStage) continue;
          const entry = await stat(join(stageDir, name)).catch(() => null);
          if (entry && entry.size > 1024 * 1024) staged = join(stageDir, name);
        }
        if (!staged) await new Promise((resolvePromise) => setTimeout(resolvePromise, 25));
      }
      assert.ok(staged, `pack was not written before exit: ${killedStderr}`);
      assert.ok(killed.kill("SIGKILL"));
      assert.equal((await killedExit).signal, "SIGKILL");
      await readFile(`${staged}.owner`);
      await runCommand(process.execPath, ["tools/gen-http-project-index.mjs", killedRoot]);
      await assert.rejects(stat(staged), { code: "ENOENT" });
      await assert.rejects(stat(`${staged}.owner`), { code: "ENOENT" });
      assert.equal(await readFile(unownedStage, "utf8"), "unowned");
      assert.equal(await readFile(liveStage, "utf8"), "active");
      await readFile(`${liveStage}.owner`);
    } finally {
      if (killed.exitCode === null && killed.signalCode === null) killed.kill("SIGKILL");
      await killedExit;
    }

    const cancelRoot = join(root, "cancel-config-read");
    await mkdir(cancelRoot);
    await writeFile(join(cancelRoot, "emuera.config"), "Search subfolders:NO\n");
    await writeFile(join(cancelRoot, "MAIN.ERB"), "@MAIN\nRETURN\n");
    const slowConfig = join(root, "slow-config.cjs");
    await writeFile(slowConfig, 'const fs = require("node:fs/promises"); const { syncBuiltinESMExports } = require("node:module"); const original = fs.open; fs.open = async (...args) => { const h = await original(...args); if (!String(args[0]).endsWith("emuera.config")) return h; return new Proxy(h, { get(target, key) { if (key === "readFile") return async (...a) => { process.stdout.write("CONFIGREAD\\n"); await new Promise(resolve => setTimeout(resolve, 200)); return target.readFile(...a); }; const value = target[key]; return typeof value === "function" ? value.bind(target) : value; } }); }; syncBuiltinESMExports();');
    const configChild = spawn(process.execPath, ["--require", slowConfig, "tools/gen-http-project-index.mjs", cancelRoot], { cwd: resolve("."), stdio: ["ignore", "pipe", "pipe"] });
    let signalled = false;
    let configOutput = "";
    let configError = "";
    configChild.stdout.on("data", (chunk) => { configOutput += chunk; if (!signalled && configOutput.includes("CONFIGREAD")) { signalled = true; configChild.kill("SIGINT"); } });
    configChild.stderr.on("data", (chunk) => { configError += chunk; });
    const configExit = new Promise((resolvePromise, reject) => { configChild.once("error", reject); configChild.once("exit", (code, signal) => resolvePromise({ code, signal })); });
    let configTimer;
    try {
      const result = await Promise.race([configExit, new Promise((_, reject) => { configTimer = setTimeout(() => reject(new Error("config cancellation timed out")), 30_000); })]);
      assert.ok(signalled);
      assert.deepEqual(result, { code: 130, signal: null }, configError);
      await assert.rejects(stat(join(cancelRoot, ".brera-project.json")), { code: "ENOENT" });
    } finally {
      clearTimeout(configTimer);
      if (configChild.exitCode === null && configChild.signalCode === null) configChild.kill("SIGKILL");
      await configExit;
    }
  }

  const changedRoot = join(root, "changed-during-pack");
  const changedSource = join(changedRoot, "ERB/MAIN.ERB");
  await mkdir(join(changedRoot, "ERB"), { recursive: true });
  await writeFile(changedSource, Buffer.alloc(2 * 1024 * 1024, 0x41));
  const bundledGenerator = await build({
    entryPoints: ["tools/gen-http-project-index.mjs"],
    external: [policyLoader],
    bundle: true,
    write: false,
    format: "esm",
    platform: "node",
    plugins: [{
      name: "change-source-after-read",
      setup(api) {
        api.onResolve({ filter: /^node:fs\/promises$/ }, (args) =>
          args.namespace === "fs-shim"
            ? { path: args.path, external: true }
            : { path: "fs-shim", namespace: "fs-shim" });
        api.onLoad({ filter: /.*/, namespace: "fs-shim" }, () => ({
          loader: "js",
          contents: `
            export * from "node:fs/promises";
            import { open as realOpen, writeFile } from "node:fs/promises";
            export async function open(path, ...args) {
              const handle = await realOpen(path, ...args);
              if (path === ${JSON.stringify(changedSource)}) {
                const read = handle.read.bind(handle);
                let changed = false;
                handle.read = async (...args) => {
                  const result = await read(...args);
                  if (!changed && result.bytesRead > 0) {
                    changed = true;
                    await writeFile(path, Buffer.alloc(2 * 1024 * 1024, 0x42));
                  }
                  return result;
                };
              }
              return handle;
            }
          `,
        }));
        api.onLoad({ filter: /generator-output\.mjs$/ }, () => ({
          loader: "js",
          contents: "export async function publishGeneratedFiles() {}",
        }));
      },
    }],
  });
  const changedRun = spawn(
    process.execPath,
    ["--input-type=module", "-e", `process.argv[2]=${JSON.stringify(changedRoot)};\n${bundledGenerator.outputFiles[0].text}`],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  changedRun.stdout.resume();
  let changedStderr = "";
  changedRun.stderr.on("data", (chunk) => { changedStderr += chunk; });
  const changedExit = await new Promise((resolvePromise, reject) => {
    changedRun.once("error", reject);
    changedRun.once("exit", (code) => resolvePromise(code));
  });
  assert.notEqual(changedExit, 0, "same-size source mutation was published");
  assert.match(changedStderr, /project file changed while packing/);
  await assert.rejects(readFile(join(changedRoot, ".brera-project.msgpack")), { code: "ENOENT" });

  const growthRoot = join(root, "growth-during-pack");
  const growthSource = join(growthRoot, "ERB/MAIN.ERB");
  await mkdir(join(growthRoot, "ERB"), { recursive: true });
  await writeFile(growthSource, "A");
  const growthGenerator = await build({
    entryPoints: ["tools/gen-http-project-index.mjs"],
    external: [policyLoader],
    bundle: true,
    write: false,
    format: "esm",
    platform: "node",
    plugins: [{
      name: "grow-source-after-estimate",
      setup(api) {
        api.onResolve({ filter: /^node:fs\/promises$/ }, (args) =>
          args.namespace === "fs-shim"
            ? { path: args.path, external: true }
            : { path: "fs-shim", namespace: "fs-shim" });
        api.onLoad({ filter: /.*/, namespace: "fs-shim" }, () => ({
          loader: "js",
          contents: `
            export * from "node:fs/promises";
            import { open as realOpen, truncate } from "node:fs/promises";
            let measured = false;
            export async function open(path, ...args) {
              const handle = await realOpen(path, ...args);
              if (path !== ${JSON.stringify(growthSource)} || measured) return handle;
              const stat = handle.stat.bind(handle);
              let calls = 0;
              handle.stat = async (...statArgs) => {
                const value = await stat(...statArgs);
                if (++calls === 2 && !measured) {
                  measured = true;
                  await truncate(path, ${64 * 1024 * 1024 + 1});
                }
                return value;
              };
              return handle;
            }
          `,
        }));
        api.onLoad({ filter: /generator-output\.mjs$/ }, () => ({
          loader: "js",
          contents: "export async function publishGeneratedFiles() {}",
        }));
      },
    }],
  });
  const growthRun = spawn(
    process.execPath,
    ["--input-type=module", "-e", `process.argv[2]=${JSON.stringify(growthRoot)};\n${growthGenerator.outputFiles[0].text}`],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  growthRun.stdout.resume();
  let growthStderr = "";
  growthRun.stderr.on("data", (chunk) => { growthStderr += chunk; });
  const growthExit = await new Promise((resolvePromise, reject) => {
    growthRun.once("error", reject);
    growthRun.once("exit", (code) => resolvePromise(code));
  });
  assert.notEqual(growthExit, 0, "pack growth beyond the estimate was published");
  assert.match(growthStderr, /project file changed while packing|output exceeds 64 MiB/);
  await assert.rejects(readFile(join(growthRoot, ".brera-project.msgpack")), { code: "ENOENT" });

  for (const failure of ["write", "stream"]) {
    const result = await runCaptured("node", ["tools/gen-http-project-index.mjs", root], {
      cwd: resolve("."),
      env: { ...process.env, BRERA_TEST_PACK_FAILURE: failure },
    });
    assert.notEqual(result.code, 0, `${failure} failure was swallowed`);
    assert.match(result.stderr, new RegExp(`forced pack ${failure} failure`));
    assert.deepEqual(
      (await readdir(root)).filter((name) => name.startsWith(".brera-generator-source-")),
      [],
      `${failure} failure left the staged pack open`,
    );
  }

  const oversized = join(root, "oversized");
  await mkdir(join(oversized, "ERB"), { recursive: true });
  await writeFile(join(oversized, "ERB/MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n");
  const huge = await open(join(oversized, "ERB/HUGE.ERB"), "w");
  try {
    await huge.truncate(64 * 1024 * 1024 + 1);
  } finally {
    await huge.close();
  }
  await writeFile(join(oversized, ".brera-project.msgpack"), "stale pack");
  await runCommand("node", ["tools/gen-http-project-index.mjs", oversized], { cwd: resolve(".") });
  const oversizedIndex = JSON.parse(await readFile(join(oversized, ".brera-project.json"), "utf8"));
  assert.deepEqual(oversizedIndex.files, ["ERB/HUGE.ERB", "ERB/MAIN.ERB"]);
  await assert.rejects(readFile(join(oversized, ".brera-project.msgpack")), { code: "ENOENT" });
} finally {
  await rm(root, { recursive: true });
}

console.log("project index ok");

function encoder(value) {
  return new TextEncoder().encode(value);
}
