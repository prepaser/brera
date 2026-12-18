import { mkdir, mkdtemp } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { delimiter, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "../..");
const temporaryRoot = resolve(process.env.BRERA_TEST_TMPDIR ?? join(root, "build/.test-tmp"));

export async function useWorkspaceTemp() {
  await mkdir(temporaryRoot, { recursive: true, mode: 0o700 });
  process.env.TMPDIR = temporaryRoot;
  process.env.TMP = temporaryRoot;
  process.env.TEMP = temporaryRoot;
  return temporaryRoot;
}

export async function makeWorkspaceTemp(prefix) {
  await mkdir(temporaryRoot, { recursive: true, mode: 0o700 });
  return await mkdtemp(join(temporaryRoot, prefix));
}

export async function goTestEnvironment(directory, overrides = {}) {
  const goTmp = join(directory, ".go-tmp");
  const goCache = overrides.GOCACHE ?? process.env.BRERA_TEST_GOCACHE ?? join(directory, ".go-cache");
  const goModCache = overrides.GOMODCACHE ?? process.env.BRERA_TEST_GOMODCACHE ?? join(root, "build/.go-mod-cache");
  const goPath = overrides.GOPATH ?? process.env.BRERA_TEST_GOPATH ?? join(root, "build/.go-path");
  await Promise.all([
    mkdir(goTmp, { recursive: true }),
    mkdir(goCache, { recursive: true }),
    mkdir(goModCache, { recursive: true }),
    mkdir(goPath, { recursive: true }),
  ]);
  const goRoot = execFileSync("go", ["env", "GOROOT"], {
    encoding: "utf8",
    env: {
      ...process.env,
      TMPDIR: directory,
      GOCACHE: goCache,
      GOMODCACHE: goModCache,
      GOPATH: goPath,
      GOTOOLCHAIN: "auto",
    },
  }).trim();
  return {
    ...process.env,
    TMPDIR: directory,
    GOTMPDIR: goTmp,
    GOCACHE: goCache,
    GOMODCACHE: goModCache,
    GOPATH: goPath,
    GOTOOLCHAIN: "local",
    PATH: `${join(goRoot, "bin")}${delimiter}${process.env.PATH ?? ""}`,
    ...overrides,
  };
}
