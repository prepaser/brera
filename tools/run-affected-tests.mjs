import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const root = resolve(".");
const scripts = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).scripts;
let testImports;

if (resolve(fileURLToPath(import.meta.url)) === resolve(process.argv[1] ?? "")) {
  const registry = validate(JSON.parse(await readFile("tests/test-impact.json", "utf8")));
  const args = new Set(process.argv.slice(2));
  const listOnly = args.has("--list");
  const fastOnly = args.has("--fast");
  const files = fastOnly ? [] : changedFiles();
  const selection = fastOnly ? { suites: [], reasons: [] } : select(files, registry);

  if (!fastOnly) {
    for (const { file, suites, tests } of selection.reasons) {
      const labels = tests.length ? [...suites, `${tests.length} direct test${tests.length === 1 ? "" : "s"}`] : suites;
      console.log(`${file}: ${labels.join(", ") || "fast only"}`);
    }
  }
  const unique = fastOnly ? fastCommands() : commandsFor(selection, registry);
  if (listOnly) {
    for (const command of unique) console.log(command);
    process.exit(0);
  }

  const results = [];
  for (const command of unique) {
    const started = performance.now();
    const result = spawnSync(command, {
      cwd: root,
      env: cleanEnvironment(),
      shell: true,
      stdio: "inherit",
    });
    results.push({ command, durationMs: performance.now() - started, status: result.status });
    if (result.status !== 0) break;
  }
  await mkdir("build", { recursive: true });
  await writeFile("build/test-affected.json", `${JSON.stringify({ version: 1, files, ...selection, results }, null, 2)}\n`);
  if (results.some(({ status }) => status !== 0)) process.exitCode = 1;
}

function changedFiles(directory = root, environment = process.env) {
  const outputs = [
    git(["diff", "--cached", "--name-only", "--no-renames", "--relative", "-z", "HEAD"], directory, environment),
    git(["diff", "--name-only", "--no-renames", "--relative", "-z"], directory, environment),
    git(["ls-files", "--others", "--exclude-standard", "-z"], directory, environment),
  ];
  return [...new Set(outputs.flatMap((value) => value.split("\0")).filter(Boolean))].sort();
}

function git(arguments_, directory, environment) {
  const result = spawnSync("git", arguments_, { cwd: directory, env: environment, encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr || "git failed");
  return result.stdout;
}

function select(files, value) {
  if (files.length === 0) {
    return {
      suites: ["precommit"],
      reasons: [{ file: "<clean-worktree>", suites: ["precommit"], tests: [] }],
    };
  }
  const suites = new Set();
  const reasons = [];
  const tests = new Set();
  for (const file of files) {
    const standalone = Object.hasOwn(value.standaloneTests, file);
    const runtime = file.startsWith("web/runtime/") && file.endsWith(".ts");
    if ((standalone || runtime || file === "brera.html") && !existsSync(file)) {
      suites.add("precommit");
      reasons.push({ file, suites: ["precommit"], tests: [] });
      continue;
    }
    if (standalone) {
      const command = `node ${file}`;
      tests.add(command);
      reasons.push({ file, suites: [], tests: [command] });
      continue;
    }
    const matched = value.rules.filter(({ pattern }) => pattern.test(file));
    const selected = matched.length === 0 ? ["precommit"] : [...new Set(matched.flatMap(({ suites }) => suites))];
    for (const suite of selected) suites.add(suite);
    const inferred = runtime || /^tests\/lib\/.*\.mjs$/u.test(file) ? testsImporting(file) : [];
    for (const test of inferred) tests.add(test);
    reasons.push({ file, suites: selected, tests: inferred });
  }
  return { suites: [...suites], reasons, tests: [...tests] };
}

function testsImporting(changed) {
  if (!testImports) {
    testImports = new Map();
    const dependencies = new Map();
    const commands = expandCommands("npm run test:precommit");
    for (const command of commands) {
      const test = /(?:^| )node (tests\/[\w./-]+\.mjs)$/u.exec(command)?.[1];
      if (!test) continue;
      const visited = new Set();
      const visit = (file) => {
        if (visited.has(file)) return;
        visited.add(file);
        if (!file.startsWith("tests/")) return;
        if (!dependencies.has(file)) dependencies.set(file, testDependencies(file));
        for (const dependency of dependencies.get(file)) visit(dependency);
      };
      visit(test);
      for (const file of visited) {
        if (!file.startsWith("tests/lib/") && !file.startsWith("web/runtime/")) continue;
        if (!testImports.has(file)) testImports.set(file, []);
        testImports.get(file).push(command);
      }
    }
  }
  return testImports.get(changed) ?? [];
}

function testDependencies(file) {
  if (!existsSync(file)) return [];
  const source = readFileSync(file, "utf8");
  const imports = ts.preProcessFile(source, true, true).importedFiles;
  const paths = new Set();
  for (const { fileName } of imports) {
    if (!fileName.startsWith(".")) continue;
    const path = relative(root, resolve(dirname(file), fileName)).split(sep).join("/");
    if (path.startsWith("tests/")) paths.add(path);
    if (path.startsWith("web/runtime/")) paths.add(path.replace(/\.js$/u, ".ts"));
  }
  // esbuild entries and inline modules use project-relative paths inside strings.
  if (imports.some(({ fileName }) => fileName === "esbuild")) {
    for (const [, path] of source.matchAll(/["'`](?:\.\/)?(web\/runtime\/[\w./-]+\.ts)["'`]/gu)) paths.add(path);
  }
  return paths;
}

function fastCommands() {
  return [
    "git diff --check",
    "git diff --cached --check",
    "node tools/check-untracked-whitespace.mjs",
    "cargo fmt --all -- --check",
    "node tools/gen-compatibility-registry.mjs --check",
    "node tools/gen-worker-protocol.mjs --check",
    "node tests/tools/affected-tests.mjs",
  ];
}

function commandsFor(selection, registry) {
  if (selection.suites.includes("precommit")) {
    const covered = new Set(expandCommands("npm run test:precommit"));
    const extra = selection.suites.filter((suite) => suite !== "precommit")
      .flatMap((suite) => registry.suites[suite].commands.flatMap((command) => expandCommands(command)));
    extra.push(...(selection.tests ?? []));
    const workspace = covered.has("cargo test --workspace");
    const alreadyRuns = command => covered.has(command) ||
      (workspace && /^cargo test -p brera-[\w-]+(?: --lib(?: \w+)?| --test \w+)?$/u.test(command));
    return ["npm run test:precommit", ...new Set(extra.filter(command => !alreadyRuns(command)))];
  }
  const commands = fastCommands();
  const testRequirements = new Map();
  for (const [name, suite] of Object.entries(registry.suites)) {
    if (name === "precommit") continue;
    for (const command of suite.commands.flatMap((entry) => expandCommands(entry))) {
      testRequirements.set(command, (testRequirements.get(command) ?? false) || suite.requiresHtml);
    }
  }
  for (const [file, requiresHtml] of Object.entries(registry.standaloneTests)) {
    testRequirements.set(`node ${file}`, requiresHtml);
  }
  if (selection.tests?.some((test) => testRequirements.get(test) ?? true) || selection.suites.some((suite) => registry.suites[suite].requiresHtml)) {
    commands.push("node tests/tools/brera-html-freshness.mjs");
  }
  for (const suite of selection.suites) commands.push(...registry.suites[suite].commands);
  if (selection.tests?.length) {
    const covered = new Set(commands.flatMap((entry) => expandCommands(entry)));
    for (const test of selection.tests) if (!covered.has(test)) commands.push(test);
  }
  return [...new Set(commands.flatMap((command) => expandCommands(command, true)))];
}

function expandCommands(command, testsOnly = false, visited = new Set()) {
  const match = /^npm run ([\w:.-]+)$/u.exec(command);
  const name = match?.[1];
  if (!name || visited.has(name) || typeof scripts[name] !== "string") return [command];
  const parts = scripts[name].split(" && ");
  if (testsOnly && !parts.every((part) => /^(?:node tests\/[\w./-]+\.mjs|npm run [\w:.-]+)$/u.test(part))) return [command];
  const next = new Set(visited).add(name);
  return parts.flatMap((part) => expandCommands(part, testsOnly, next));
}

function cleanEnvironment() {
  const env = { ...process.env };
  delete env.BRERA_TEST_SKIP_FULL_RUNTIME_BUILD;
  return env;
}

function validate(value) {
  assert.equal(value?.version, 1, "impact registry version");
  assert.ok(value.suites && typeof value.suites === "object", "impact suites");
  assert.ok(value.standaloneTests && typeof value.standaloneTests === "object" && !Array.isArray(value.standaloneTests), "standalone tests");
  for (const [file, requiresHtml] of Object.entries(value.standaloneTests)) {
    assert.match(file, /^tests\/[\w./-]+\.mjs$/u, "standalone test path");
    assert.equal(typeof requiresHtml, "boolean", `${file} requiresHtml`);
  }
  assert.ok(Array.isArray(value.rules), "impact rules");
  const suites = Object.fromEntries(Object.entries(value.suites).map(([name, definition]) => {
    assert.ok(definition && typeof definition === "object" && !Array.isArray(definition), `${name} suite definition`);
    assert.ok(Array.isArray(definition.commands), `${name} suite commands`);
    assert.ok(definition.commands.every((command) => typeof command === "string" && command.trim()), `${name} suite command`);
    assert.equal(typeof definition.requiresHtml, "boolean", `${name} suite requiresHtml`);
    return [name, { ...definition }];
  }));
  const rules = value.rules.map((rule) => ({ ...rule, pattern: new RegExp(rule.match, "u") }));
  for (const rule of rules) for (const suite of rule.suites) assert.ok(suites[suite], `unknown suite ${suite}`);
  return { ...value, suites, rules };
}

export { changedFiles, commandsFor, expandCommands, select, validate };
