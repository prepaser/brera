import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFile, mkdtemp, mkdir, readFile, readdir, rename, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { changedFiles, commandsFor, expandCommands, select, validate } from "../../tools/run-affected-tests.mjs";

const wrapper = "tools/with-env.mjs";
const wrapped = spawnSync(process.execPath, [wrapper, "BRERA_WRAPPER_OVERRIDE=new=value", "BRERA_WRAPPER_EMPTY=", "--", process.execPath, "-e", "process.stdout.write(JSON.stringify([process.env.BRERA_WRAPPER_OVERRIDE, process.env.BRERA_WRAPPER_EMPTY, process.env.BRERA_WRAPPER_KEEP]))"], {
  encoding: "utf8",
  env: { ...process.env, BRERA_WRAPPER_OVERRIDE: "old", BRERA_WRAPPER_KEEP: "kept" },
});
assert.equal(wrapped.status, 0, wrapped.stderr);
assert.deepEqual(JSON.parse(wrapped.stdout), ["new=value", "", "kept"]);
const wrappedFailure = spawnSync(process.execPath, [wrapper, "BRERA_WRAPPER_TEST=1", "--", process.execPath, "-e", "process.exit(17)"], { encoding: "utf8" });
assert.equal(wrappedFailure.status, 17, wrappedFailure.stderr);
if (process.platform !== "win32") {
  const signaled = spawnSync(process.execPath, [wrapper, "BRERA_WRAPPER_TEST=1", "--", process.execPath, "-e", "process.kill(process.pid, 'SIGTERM')"]);
  assert.equal(signaled.signal, "SIGTERM");
}

const registry = validate(JSON.parse(await readFile("tests/test-impact.json", "utf8")));
const suites = (...files) => select(files, registry).suites.sort();

assert.deepEqual(suites(), ["precommit"]);
assert.deepEqual(suites("tests/load-report-browser.mjs"), ["load-report"]);
for (const file of ["crates/brera-wasm/src/codec.rs", "crates/brera-codec/src/esav.rs", "crates/brera-codec/src/legacy_text.rs", "crates/brera-codec/src/lib.rs"]) {
  assert.ok(commandsFor(select([file], registry), registry).includes("node tools/with-env.mjs BRERA_SKIP_BUILD=1 -- node tests/runtime.mjs"));
}
assert.deepEqual(suites("tests/settings-editor-browser.mjs"), ["settings-editor"]);
assert.deepEqual(suites("crates/brera-core/src/parser.rs"), ["html-freshness", "rust-core"]);
assert.deepEqual(suites("crates/brera-core/src/commands/runtime_control.rs"), ["html-freshness", "runtime-exit", "rust-core"]);
for (const name of ["mod", "regex_blocks", "regex_compat", "regex_group_layout", "regex_shared", "regex_utf16_pattern"]) {
  assert.deepEqual(suites(`crates/brera-regex/src/regex/${name}.rs`), ["emuera-compat", "rust-core", "rust-regex"]);
}
assert.deepEqual(suites("crates/brera-string/src/era_string.rs"), ["emuera-compat", "rust-core", "rust-string"]);
assert.deepEqual(suites("crates/brera-model/src/program.rs"), ["precommit"]);
assert.deepEqual(suites("crates/brera-core/src/pure_builtin.rs"), ["emuera-compat", "html-freshness", "rust-core", "rust-regex"]);
assert.deepEqual(suites("docs/runtime.md"), []);
assert.deepEqual(suites("crates/brera-vm/src/vm.rs"), ["html-freshness", "load-report", "runtime-exit", "rust-vm"]);
assert.deepEqual(suites("web/runtime/console-model.ts"), ["browser-console", "browser-media", "browser-runtime", "soak-synthetic", "typescript"]);
assert.deepEqual(suites("spec/protocol.json"), ["console-choices", "protocol", "rust-core", "rust-model", "rust-vm", "rust-wasm", "typescript"]);
assert.deepEqual(suites("tests/regex-shared-cases.json"), ["emuera-compat", "rust-core", "rust-regex"]);
assert.deepEqual(suites("tests/regex-balancing-cases.json"), ["emuera-compat", "rust-core", "rust-regex"]);
assert.deepEqual(suites("cmd/brera-gen/main.go"), ["app-build", "browser-player", "browser-single-html", "go", "player-build"]);
assert.deepEqual(suites("cmd/brera-player/main.go"), ["browser-player", "browser-single-html", "go", "player-build"]);
assert.deepEqual(suites("cmd/brera/main.go"), ["app-build", "go"]);
assert.deepEqual(suites("cmd/brera-gen/atomic_output_unix.go"), ["app-build", "browser-player", "browser-single-html", "go", "player-build"]);
assert.deepEqual(suites("internal/launcher/launcher.go"), ["app-build", "go", "player-build"]);
assert.deepEqual(suites("internal/launcher/safelog/safelog.go"), ["app-build", "go", "player-build"]);
assert.deepEqual(suites("internal/desktop/desktop.go"), ["app-build", "go", "player-build", "recent-selections"]);
assert.deepEqual(suites("tests/recent-selection-store.mjs"), ["recent-selections"]);
assert.deepEqual(suites("tests/recent-selection-browser.mjs"), ["recent-selections"]);
assert.deepEqual(suites("tests/recent-selection-desktop-browser.mjs"), ["recent-selections"]);
assert.deepEqual(suites("tests/quick-shortcuts-browser.mjs"), ["quick-shortcuts"]);
assert.deepEqual(suites("tests/quick-scope-browser.mjs"), ["quick-shortcuts"]);
assert.deepEqual(suites("tests/selection-cancel-browser.mjs"), ["selection-pause"]);
assert.deepEqual(suites("tests/raw-quick-rejection-browser.mjs"), ["browser-runtime"]);
assert.deepEqual(suites("tests/trace.mjs"), ["trace"]);
assert.deepEqual(suites("crates/brera-cli/src/trace.rs"), ["rust-cli", "trace"]);
assert.deepEqual(suites("tests/runtime-exit-browser.mjs"), ["runtime-exit"]);
assert.deepEqual(suites("tests/provider-probe.mjs"), ["provider-harness"]);
assert.deepEqual(suites("tests/editor-source-session.mjs"), ["editor-state", "typescript"]);
assert.deepEqual(suites("tests/launch-transaction.mjs"), ["launch-transaction"]);
assert.deepEqual(suites("web/runtime/active-game.ts"), ["browser-player", "browser-runtime", "launch-session", "launch-transaction", "runtime-exit", "selection-pause", "typescript"]);
assert.deepEqual(suites("tests/automatic-choice-browser.mjs"), ["console-choices"]);
assert.deepEqual(suites("tests/console-button-group-browser.mjs"), ["console-choices"]);
assert.deepEqual(suites("web/runtime/selection-operation.ts"), ["browser-runtime", "launch-transaction", "selection-pause", "typescript"]);
assert.deepEqual(suites("tools/build-player.mjs"), ["player-build"]);
assert.deepEqual(suites("tools/build-app.mjs"), ["app-build"]);
assert.deepEqual(suites("tools/build-desktop.mjs"), ["app-build", "desktop-build", "player-build"]);
assert.deepEqual(suites("tests/tools/player-build-smoke.mjs"), ["player-build"]);
assert.deepEqual(suites("tests/tools/app-build-smoke.mjs"), ["app-build"]);
assert.deepEqual(suites("tests/tools/smoke-workspace.mjs"), ["app-build", "player-build"]);
assert.deepEqual(suites("tests/tools/desktop-build-publish.mjs"), ["desktop-build"]);
assert.deepEqual(suites("tests/desktop-bridge-browser.mjs"), ["browser-runtime", "protocol"]);
assert.deepEqual(suites("spec/builtins.json"), ["builtin-registry", "replay-timepoint", "runtime-exit", "rust-core", "rust-model", "rust-vm"]);
for (const file of ["spec/builtins.json", "crates/brera-vm/src/vm/compatibility.rs"]) {
  assert.ok(commandsFor(select([file], registry), registry).includes("node tests/replay-timepoint-browser.mjs"), file);
}
assert.ok(commandsFor(select(["web/runtime/replay-session.ts"], registry), registry).includes("node tests/replay-import-browser.mjs"));
assert.deepEqual(suites("spec/runtime-config.json"), ["generator-output", "language-specs", "runtime-config", "rust-core", "rust-model", "rust-vm"]);
for (const path of ["project-scan-policy", "provider-paths", "provider-project", "runtime-config.generated", "text-codec"]) {
  assert.ok(commandsFor(select([`web/runtime/${path}.ts`], registry), registry).includes("node tests/project-index.mjs"));
}
assert.deepEqual(suites("tests/continuation.mjs"), ["browser-runtime", "protocol"]);
assert.deepEqual(suites("tests/runtime-timers.mjs"), ["browser-runtime", "protocol"]);
assert.deepEqual(suites("runtime/fonts/brera-era-mono-core.woff2"), ["browser-single-html", "console-choices", "go", "visual"]);
assert.deepEqual(suites("tests/tools/brera-html-freshness.mjs"), ["html-freshness"]);
assert.deepEqual(suites("tools/gen-builtin-registry.mjs"), ["builtin-registry", "generator-output", "rust-core", "rust-model", "rust-vm"]);
assert.deepEqual(suites("tools/builtin-behavior-overrides.mjs"), ["builtin-registry", "runtime-exit"]);
assert.deepEqual(suites("web/runtime/project.ts"), ["audio-channels", "browser-media", "browser-persistence", "browser-runtime", "extension-ui", "sprite-resources", "typescript"]);
assert.ok(commandsFor(select(["web/runtime/settings-store.ts"], registry), registry).includes("node tests/extension-manager-browser.mjs"));
assert.deepEqual(suites("tests/audio-browser.mjs"), ["audio-channels"]);
assert.deepEqual(suites("tests/data-table-compat-browser.mjs"), ["emuera-compat"]);
assert.deepEqual(suites("crates/brera-vm/src/data_table_query.rs"), ["emuera-compat", "html-freshness", "rust-vm"]);
assert.deepEqual(suites("web/runtime/client-background.ts"), ["browser-media", "browser-runtime", "typescript"]);
assert.ok(suites("web/runtime/console-hit-test.ts").includes("input-boundaries"));
assert.ok(suites("web/runtime/console-hit-test.ts").includes("choice-hit-testing"));
assert.deepEqual(suites("unknown.file"), ["precommit"]);
assert.deepEqual(suites("package.json"), ["precommit"]);
assert.ok(suites("unknown.file", "crates/brera-vm/src/vm.rs").includes("precommit"));

const repository = await mkdtemp(join(tmpdir(), "brera-affected-git-"));
try {
  const environment = { ...process.env, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(repository, "global-config") };
  for (const key of ["GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_CONFIG_COUNT", "GIT_CONFIG_PARAMETERS", "GIT_NAMESPACE", "GIT_SHALLOW_FILE", "GIT_TEMPLATE_DIR"]) delete environment[key];
  const git = (...args) => execFileSync("git", args, { cwd: repository, env: environment, stdio: "pipe" });
  await mkdir(join(repository, "crates/brera-vm/src"), { recursive: true });
  await mkdir(join(repository, "crates/brera-core/src"), { recursive: true });
  const vm = join(repository, "crates/brera-vm/src/test.rs");
  const core = join(repository, "crates/brera-core/src/test.rs");
  await writeFile(vm, "vm old\n");
  await writeFile(core, "core old\n");
  await mkdir(join(repository, "tests"));
  await copyFile("tests/test-impact.json", join(repository, "tests/test-impact.json"));
  await copyFile("tests/editor-state.mjs", join(repository, "tests/editor-state.mjs"));
  const html = join(repository, "brera.html");
  await writeFile(html, "old HTML\n");
  git("init", "-q");
  git("add", ".");
  git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "-c", `core.hooksPath=${join(repository, "no-hooks")}`, "commit", "-qm", "fixture");
  const affectedList = () => execFileSync(process.execPath, [resolve("tools/run-affected-tests.mjs"), "--list"], {
    cwd: repository, env: environment, encoding: "utf8",
  }).split(/\r?\n/u);
  await writeFile(html, "new HTML\n");
  assert.ok(affectedList().includes("node tests/tools/brera-html-freshness.mjs"));
  git("add", "brera.html");
  assert.ok(affectedList().includes("node tests/tools/brera-html-freshness.mjs"));
  git("reset", "-q", "HEAD", "--", "brera.html");
  await unlink(html);
  assert.ok(affectedList().includes("npm run test:precommit"));
  git("add", "brera.html");
  assert.ok(affectedList().includes("npm run test:precommit"));
  git("reset", "-q", "HEAD", "--", "brera.html");
  git("checkout", "--", "brera.html");
  await mkdir(join(repository, "web/runtime"), { recursive: true });
  const session = join(repository, "web/runtime/session-operations.ts");
  await writeFile(session, "export {};\n");
  const plan = execFileSync(process.execPath, [resolve("tools/run-affected-tests.mjs"), "--list"], {
    cwd: repository, env: environment, encoding: "utf8",
  });
  assert.ok(plan.split(/\r?\n/u).includes("node tests/editor-state.mjs"));
  await unlink(session);
  await writeFile(vm, "vm staged\n");
  await writeFile(core, "core staged\n");
  git("add", "-A");
  await writeFile(vm, "vm old\n");
  assert.deepEqual(changedFiles(repository, environment), ["crates/brera-core/src/test.rs", "crates/brera-vm/src/test.rs"]);
  git("reset", "--hard", "-q", "HEAD");
  await rename(vm, join(repository, "crates/brera-core/src/moved.rs"));
  git("add", "-A");
  assert.deepEqual(changedFiles(repository, environment), ["crates/brera-core/src/moved.rs", "crates/brera-vm/src/test.rs"]);
  await writeFile(join(repository, "crates/brera-vm/src/new\nline.rs"), "x\n");
  assert.ok(changedFiles(repository, environment).includes("crates/brera-vm/src/new\nline.rs"));
  const whitespaceCheck = () => spawnSync(process.execPath, [resolve("tools/check-untracked-whitespace.mjs")], {
    cwd: repository, env: environment, encoding: "utf8",
  });
  try {
    await symlink(join(repository, "crates/brera-vm/src"), join(repository, "directory-link"), "dir");
  } catch (error) {
    if (process.platform !== "win32" || !["EPERM", "EACCES"].includes(error?.code)) throw error;
  }
  assert.equal(whitespaceCheck().status, 0);
  if (process.platform !== "win32") {
    const rawPath = Buffer.concat([Buffer.from(`${repository}/raw-`), Buffer.from([0xff]), Buffer.from(".txt")]);
    await writeFile(rawPath, "clean\n");
    assert.equal(whitespaceCheck().status, 0);
    await writeFile(rawPath, "trailing \n");
    const rawWhitespace = whitespaceCheck();
    assert.equal(rawWhitespace.status, 1);
    assert.match(rawWhitespace.stderr, /untracked path bytes: .*ff/);
    assert.match(rawWhitespace.stderr, /trailing whitespace/);
    await writeFile(join(repository, ".gitattributes"), "*.txt whitespace=-trailing-space\n");
    git("add", ".gitattributes");
    const validPath = join(repository, "valid.txt");
    await writeFile(validPath, "trailing \n");
    assert.equal(whitespaceCheck().status, 0);
    const newlinePath = Buffer.concat([Buffer.from(`${repository}/raw-\n`), Buffer.from([0xff]), Buffer.from(".txt")]);
    await writeFile(newlinePath, "trailing \n");
    assert.equal(whitespaceCheck().status, 0);
    await unlink(newlinePath);
    const trailingNewlinePath = Buffer.concat([Buffer.from(`${repository}/raw-`), Buffer.from([0xff, 0x0a])]);
    await writeFile(trailingNewlinePath, "clean\n");
    assert.equal(whitespaceCheck().status, 0);
    await writeFile(trailingNewlinePath, "trailing \n");
    assert.equal(whitespaceCheck().status, 1);
    await unlink(trailingNewlinePath);
    await unlink(validPath);
    await unlink(rawPath);
  }
  await writeFile(join(repository, "crates/brera-vm/src/new\nline.rs"), "x \n");
  const whitespace = whitespaceCheck();
  assert.equal(whitespace.status, 1);
  assert.match(whitespace.stderr, /trailing whitespace/);
} finally {
  await rm(repository, { recursive: true, force: true });
}

const commands = files => commandsFor(select(files, registry), registry);
for (const name of ["syntax", "compatibility", "project-data", "runtime-config", "variables"]) {
  const selected = commands([`spec/${name}.json`]);
  assert.equal(selected.filter(command => command === "node tools/validate-language-specs.mjs").length, 1, name);
}
assert.equal(commands(["spec/syntax.json"]).filter(command => command === "node tools/gen-runtime-config-registry.mjs --check").length, 0);
assert.equal(commands(["tools/validate-language-specs.mjs"]).filter(command => command === "node tools/gen-runtime-config-registry.mjs --check").length, 0);
assert.equal(commands(["tools/runtime-config-validation.mjs"]).filter(command => command === "node tools/gen-runtime-config-registry.mjs --check").length, 1);
assert.equal(commands(["tools/runtime-config-validation.mjs"]).filter(command => command === "node tools/validate-language-specs.mjs").length, 1);
for (const file of ["runtime/style.css", "runtime/fonts/brera-era-mono.woff2", "tests/visual/console.png", "tests/visual-regression.mjs"]) {
  const selected = commands([file]);
  assert.equal(selected.filter(command => command === "node tests/visual-regression.mjs").length, 1, file);
}
assert.equal(commands(["runtime/style.css", "web/runtime/console-model.ts"]).filter(command => command === "node tests/visual-regression.mjs").length, 1);
assert.ok(!commands(["brera.html"]).includes("node tests/visual-regression.mjs"));
const browserHelper = ["tests/lib/browser.mjs"];
assert.deepEqual(select(browserHelper, registry).suites.sort(), ["audio-channels", "browser-console", "browser-executable", "choice-hit-testing"]);
for (const test of ["quick-shortcuts-browser", "recent-selection-browser", "player-runtime-browser", "desktop-bridge-browser"]) {
  assert.equal(commands(browserHelper).filter(command => command === `node tests/${test}.mjs`).length, 1, test);
}
assert.ok(commands(["web/runtime/runtime-host-bridge.ts"]).includes("node tests/selection-pause-lifecycle.mjs"));
assert.ok(commands(browserHelper).includes("node tools/with-env.mjs BRERA_SKIP_BUILD=1 -- node tests/runtime.mjs"));
assert.ok(commands(["tools/check-project-admission.mjs"]).includes("node tests/tools/project-admission.mjs"));
for (const test of ["audio-browser", "quick-compatibility-browser"]) {
  assert.equal(commands(browserHelper).filter(command => command === `node tests/${test}.mjs`).length, 1, test);
}
assert.equal(commands([...browserHelper, "tests/audio-browser.mjs"]).filter(command => command === "node tests/audio-browser.mjs").length, 1);
assert.ok(commands(["web/runtime/desktop-page.ts"]).includes("node tests/desktop-bridge-browser.mjs"));
const consoleCommands = commands(["web/runtime/console-model-core.ts"]);
for (const test of ["replay-import-browser", "choice-whitespace", "console-display-line-browser", "console-layout-browser", "console-renderer-browser", "console-choice-browser"]) {
  assert.equal(consoleCommands.filter(command => command === `node tests/${test}.mjs`).length, 1, test);
}
for (const source of ["sha256", "provider-paths", "provider-policy", "provider-digest", "runtime-helpers"]) {
  assert.ok(commands([`web/runtime/${source}.ts`]).includes("node tests/zip-project-browser.mjs"), source);
}
for (const source of ["sha256", "runtime-helpers"]) {
  assert.ok(commands([`web/runtime/${source}.ts`]).includes("node tests/replay-fingerprint-worker.mjs"), source);
}
for (const file of [
  ...["builtins", "compatibility", "project-data", "runtime-config", "syntax", "variables"].map(name => `spec/${name}.json`),
  ...["builtin", "compatibility", "runtime-config", "variable"].map(name => `tools/gen-${name}-registry.mjs`),
]) {
  assert.equal(commands([file]).filter(command => command === "cargo test -p brera-model --lib").length, 1, file);
}
const freshness = "node tests/tools/brera-html-freshness.mjs";
assert.ok(commands(["crates/brera-codec/src/project.rs"]).includes(freshness));
assert.ok(!commands(["crates/brera-codec/tests/quick.rs"]).includes(freshness));
for (const file of ["tests/lib/benchmark.mjs", "tests/lib/save-path.mjs", "tests/lib/load-heap-trace.mjs"]) {
  assert.ok(select([file], registry).tests.length > 0, file);
  assert.ok(!commands([file]).includes(freshness), file);
}
assert.ok(commands(browserHelper).includes(freshness));
assert.ok(commandsFor({ suites: [], tests: ["node tests/unregistered.mjs"] }, registry).includes(freshness));
assert.equal(commands(["crates/brera-vm/src/vm.rs"]).filter(command => command === freshness).length, 1);
assert.ok(commands(["crates/brera-vm/src/vm.rs"]).indexOf(freshness) < commands(["crates/brera-vm/src/vm.rs"]).indexOf("cargo test -p brera-vm --lib"));
for (const file of ["crates/brera-core/src/expr/compiler.rs", "crates/brera-vm/src/vm/variables.rs"]) {
  assert.equal(commands([file]).filter(command => command === freshness).length, 1, file);
}
assert.ok(!commands(["crates/brera-vm/src/vm/tests/expression.rs"]).includes(freshness));
assert.equal(commands(["tests/load-report-browser.mjs"]).filter(command => command === freshness).length, 1);
assert.equal(commands(["tests/selection-cancel-browser.mjs"]).filter(command => command === freshness).length, 1);
assert.equal(commands(["tests/runtime-exit-browser.mjs"]).filter(command => command === freshness).length, 1);
assert.ok(commands(["tests/runtime-exit-browser.mjs"]).indexOf(freshness) < commands(["tests/runtime-exit-browser.mjs"]).indexOf("node tests/runtime-exit-browser.mjs"));
assert.ok(commands(["tests/trace.mjs"]).includes("node tests/trace.mjs"));
assert.equal(commands(["tests/provider-probe.mjs"]).filter(command => command === freshness).length, 0);
assert.equal(commands(["tests/launch-transaction.mjs"]).filter(command => command === freshness).length, 0);
assert.equal(commands(["tests/tools/brera-html-freshness.mjs"]).filter(command => command === freshness).length, 1);
const htmlOnlyCommands = commands(["brera.html"]);
assert.equal(htmlOnlyCommands.filter(command => command === freshness).length, 1);
assert.ok(htmlOnlyCommands.includes("node tools/with-env.mjs BRERA_SKIP_BUILD=1 -- node tests/runtime.mjs"));
assert.ok(htmlOnlyCommands.includes("node tests/size-gate.mjs"));
assert.ok(htmlOnlyCommands.indexOf(freshness) < htmlOnlyCommands.indexOf("node tools/with-env.mjs BRERA_SKIP_BUILD=1 -- node tests/runtime.mjs"));
assert.ok(htmlOnlyCommands.indexOf(freshness) < htmlOnlyCommands.indexOf("node tests/size-gate.mjs"));
const sourceOnlyCommands = commands(["web/runtime/session-operations.ts"]);
const htmlWithSourceCommands = commands(["brera.html", "web/runtime/session-operations.ts"]);
assert.ok(!htmlWithSourceCommands.includes("npm run test:precommit"));
assert.equal(htmlWithSourceCommands.filter(command => command === freshness).length, 1);
assert.ok(sourceOnlyCommands.every(command => htmlWithSourceCommands.includes(command)));
assert.ok(htmlWithSourceCommands.indexOf(freshness) < htmlWithSourceCommands.indexOf("node tests/project-selection-browser.mjs"));
const fallback = commands(["runtime/style.css", "brera.html", "crates/brera-vm/src/vm.rs", "tests/choice-whitespace-cases.json", "unknown.file"]);
assert.equal(fallback[0], "npm run test:precommit");
assert.ok(!fallback.some(command => command.startsWith("cargo test")));
for (const command of ["node tests/size-gate.mjs", "node tests/visual-regression.mjs"]) assert.equal(fallback.filter(value => value === command).length, 1);
for (const test of ["html-division-browser", "console-choice-browser", "html-island-browser"]) assert.ok(commands(["runtime/style.css"]).includes(`node tests/${test}.mjs`));
assert.ok(commands(["web/runtime/runtime-config.generated.ts"]).includes("node tools/gen-runtime-config-registry.mjs --check"));
const whitespaceCommands = commands(["tests/choice-whitespace-cases.json"]);
assert.ok(whitespaceCommands.includes("node tests/choice-whitespace.mjs"));
assert.ok(whitespaceCommands.includes("cargo test -p brera-vm --lib matches_shared_choice_whitespace_cases"));
assert.ok(!whitespaceCommands.includes("node tests/audio-browser.mjs"));
assert.ok(commands(["brera.html", "docs/runtime.md"]).includes(freshness));
assert.deepEqual(commands([]), ["npm run test:precommit"]);
for (const test of ["console-button-group-browser", "automatic-choice-browser"]) {
  assert.equal(commands(["tests/automatic-choice-browser.mjs"]).filter(command => command === `node tests/${test}.mjs`).length, 1);
}

const precommit = expandCommands("npm run test:precommit");
assert.equal(precommit.filter(command => command === freshness).length, 1);
for (const command of ["git diff --check", "git diff --cached --check", "node tools/check-untracked-whitespace.mjs"]) {
  assert.ok(precommit.includes(command));
  assert.ok(commands(["crates/brera-core/src/parser.rs"]).includes(command));
}

for (const [source, test] of [
  ["web/runtime/editor-source-operation.ts", "node tests/selection-pause-lifecycle.mjs"],
  ["web/runtime/provider-internals.ts", "node tests/provider-overlay-resource-browser.mjs"],
  ["web/runtime/provider-webdav.ts", "node tests/provider-webdav-response-body.mjs"],
  ["web/runtime/session-operations.ts", "node tests/editor-state.mjs"],
  ["web/runtime/console-layout.ts", "node tests/console-layout.mjs"],
  ["web/runtime/provider-http.ts", "node tests/provider-probe.mjs"],
  ["web/runtime/public.ts", "node tests/transport-lifecycle.mjs"],
]) {
  const selection = select([source], registry);
  assert.ok(selection.tests.includes(test), source);
  assert.equal(commandsFor(selection, registry).filter(command => command === test).length, 1, source);
}
const runtimePlan = commands(["web/runtime/controller.ts"]).flatMap(command => expandCommands(command));
assert.equal(runtimePlan.filter(command => command.endsWith("node tests/soak-synthetic.mjs")).length, 1);
assert.deepEqual(commands(["web/runtime/deleted-module.ts"]), ["npm run test:precommit"]);
for (const [source, test] of [
  ["web/runtime/project-scan.ts", "node tests/tools/project-admission.mjs"],
  ["web/runtime/reload-watch.ts", "node tests/player-quick-reload-browser.mjs"],
  ["web/runtime/reload-watch.ts", "node tests/replay-resource-reload-browser.mjs"],
  ["web/runtime/idb.ts", "node tests/zip-project-browser.mjs"],
  ["web/runtime/idb.ts", "node tests/extension-library-browser.mjs"],
  ["crates/brera-cli/src/main.rs", "cargo test -p brera-cli"],
  ["crates/brera-cli/src/trace.rs", "cargo test -p brera-cli"],
]) assert.ok(commands([source]).includes(test), source);

const fast = commands(["docs/runtime.md"]);
for (const [file, requiresHtml] of Object.entries(registry.standaloneTests)) {
  assert.ok(precommit.includes(`node ${file}`), file);
  const extra = commands([file]).filter(command => !fast.includes(command));
  assert.deepEqual(extra, [...(requiresHtml ? [freshness] : []), `node ${file}`], file);
}
const mixed = commands(["tests/provider.mjs", "web/runtime/editor-source-operation.ts"]);
assert.ok(mixed.includes("node tests/provider.mjs"));
assert.ok(mixed.includes("node tests/selection-pause-lifecycle.mjs"));
assert.ok(mixed.includes(freshness));
assert.deepEqual(commands(["tests/nonexistent.mjs"]), ["npm run test:precommit"]);
const deletedRegistry = {
  ...registry,
  standaloneTests: { ...registry.standaloneTests, "tests/deleted-test.mjs": false },
  rules: [{ pattern: /^tests\/deleted-test\.mjs$/u, suites: ["browser-persistence"] }],
};
assert.deepEqual(commandsFor(select(["tests/deleted-test.mjs"], deletedRegistry), deletedRegistry), ["npm run test:precommit"]);
const release = new Set(expandCommands("npm run test:release"));
const portable = expandCommands("npm run test:release:portable");
const releasePerformance = expandCommands("npm run test:release:performance");
for (const command of ["node tests/size-gate.mjs", "node tests/visual-regression.mjs"]) assert.ok(portable.includes(command));
for (const command of ["node tests/performance-gate.mjs", "node tests/performance-suite.mjs"]) assert.ok(releasePerformance.includes(command));
for (const definition of Object.values(registry.suites)) {
  for (const command of definition.commands.flatMap((entry) => expandCommands(entry))) {
    if (/^(?:node tools\/with-env\.mjs BRERA_SKIP_BUILD=1 -- )?node tests\//u.test(command)) {
      assert.ok(release.has(command), `full release gate omits ${command}`);
    }
  }
}
for (const command of [
  "node tests/diagnostics-redaction.mjs",
  "node tests/tools/generator-output.mjs",
  "node tests/tools/affected-tests.mjs",
  "node tests/tools/fuzz-suite.mjs",
]) assert.equal(precommit.filter(value => value === command).length, 1, command);
assert.equal(precommit.filter(command => command === "node tests/sprite-resource-browser.mjs").length, 1);
const entries = new Set([...release].flatMap(command => /(?:^| )node (tests\/[\w./-]+\.mjs)$/u.exec(command)?.slice(1) ?? []));
for (const name of await readdir("tests")) {
  if (name.endsWith(".mjs")) assert.ok(entries.has(`tests/${name}`), `unregistered test entrypoint: tests/${name}`);
}
for (const name of await readdir("tests/tools")) {
  if (name.endsWith(".mjs") && !["smoke-workspace.mjs", "desktop-publication-recovery.mjs"].includes(name)) {
    assert.ok(entries.has(`tests/tools/${name}`), `unregistered test entrypoint: tests/tools/${name}`);
  }
}
assert.match(await readFile("tests/tools/desktop-build-publish.mjs", "utf8"), /import\(["']\.\/desktop-publication-recovery\.mjs["']\)/u);
assert.ok(commands(["tools/run-fuzz-suite.mjs"]).includes("node tests/tools/fuzz-suite.mjs"));
for (const path of ["tools/run-budgeted.mjs", "tests/resource-budget.mjs"]) {
  assert.ok(commands([path]).includes("node tests/resource-budget.mjs"));
}

assert.throws(() => validate({ version: 1, standaloneTests: {}, suites: { array: ["node test.mjs"] }, rules: [] }), /array suite definition/);
assert.throws(() => validate({ version: 1, standaloneTests: {}, suites: { broken: { commands: [""], requiresHtml: false } }, rules: [] }), /broken suite command/);
assert.throws(() => validate({ version: 1, standaloneTests: {}, suites: { broken: { commands: ["node broken.mjs"], requiresHtml: "yes" } }, rules: [] }), /broken suite requiresHtml/);
console.log("affected test selection ok");
