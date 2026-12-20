import { RUNTIME_CONFIG_LAYERS, RUNTIME_CONFIG_SETTINGS } from "./runtime-config.generated.js";
import type { ProviderFile } from "./provider-types.js";
import { isRuntimeConfigFile, normalizeScanPath, projectExtension } from "./provider-project.js";
import { decodeProjectText } from "./text-codec.js";

export const MAX_PROJECT_DIRECTORIES = 2048;
export const MAX_PROJECT_FILES = 20_000;
export const SCAN_READ_CONCURRENCY = 16;

export function isProjectExtensionPath(path: string): boolean {
  return normalizeScanPath(path).split("/", 1)[0]?.toLowerCase() === "extensions";
}

export interface ScanPolicy {
  readonly searchSubdirectory: boolean;
  readonly sortWithFilename: boolean;
}

const SCAN_CONFIG_CODES = ["SearchSubdirectory", "SortWithFilename", "UseSaveFolder"] as const;
const SCAN_CONFIG_SPECS = new Map(
  RUNTIME_CONFIG_SETTINGS
    .filter(({ code }) => SCAN_CONFIG_CODES.includes(code as typeof SCAN_CONFIG_CODES[number]))
    .map((spec) => [spec.code, spec]),
);
const SCAN_CONFIG_ALIASES = new Map(
  [...SCAN_CONFIG_SPECS.values()].flatMap((spec) =>
    [spec.code, spec.japanese, spec.english].map((alias) => [alias.toUpperCase(), spec] as const)
  ),
);
export const DEFAULT_SCAN_POLICY: ScanPolicy = {
  searchSubdirectory: SCAN_CONFIG_SPECS.get("SearchSubdirectory")?.default === 1,
  sortWithFilename: SCAN_CONFIG_SPECS.get("SortWithFilename")?.default === 1,
};

export function runtimeConfigPaths(paths: readonly string[]): string[] {
  const selected: string[] = [];
  for (const layer of [...RUNTIME_CONFIG_LAYERS].sort((left, right) => left.rank - right.rank)) {
    const path = selectRuntimeConfigPath(paths, layer.path) ??
      (layer.fallbackPath ? selectRuntimeConfigPath(paths, layer.fallbackPath) : undefined);
    if (path) selected.push(path);
  }
  return selected;
}

function selectRuntimeConfigPath(
  paths: readonly string[],
  expected: string,
): string | undefined {
  const normalizedExpected = normalizeScanPath(expected);
  const exact = paths.filter((path) => normalizeScanPath(path) === normalizedExpected);
  if (exact.length > 1) {
    throw new Error(`runtime config path ${normalizedExpected} is duplicated`);
  }
  if (exact.length) return exact[0];
  const folded = paths.filter((path) =>
    normalizeScanPath(path).toLowerCase() === normalizedExpected.toLowerCase()
  );
  if (folded.length > 1) {
    throw new Error(`runtime config path ${normalizedExpected} has ambiguous case-insensitive matches`);
  }
  return folded[0];
}

function booleanSettings(files: readonly (ProviderFile | { path: string; text: string })[]) {
  const values = new Map<string, boolean>();
  for (const code of SCAN_CONFIG_CODES) {
    const spec = SCAN_CONFIG_SPECS.get(code);
    if (spec) values.set(code, spec.default === 1);
  }
  for (const path of runtimeConfigPaths(files.map(({ path }) => path))) {
    const normalized = normalizeScanPath(path);
    const layer = RUNTIME_CONFIG_LAYERS.find((candidate) =>
      normalizeScanPath(candidate.path).toLowerCase() === normalized.toLowerCase() ||
      (candidate.fallbackPath !== undefined &&
        normalizeScanPath(candidate.fallbackPath).toLowerCase() === normalized.toLowerCase())
    );
    const file = files.find((candidate) => normalizeScanPath(candidate.path) === normalized);
    if (!layer || !file) continue;
    const text = "data" in file ? decodeProjectText(file.data) : file.text;
    for (const raw of text.replace(/\r\n?/g, "\n").split("\n")) {
      const line = trimScanBoolean(raw.replace(/^\uFEFF+/, ""));
      if (!line || line.startsWith(";")) continue;
      const separator = line.indexOf(":");
      if (separator < 0) continue;
      const spec = SCAN_CONFIG_ALIASES.get(asciiUppercase(trimScanBoolean(line.slice(0, separator))));
      if (!spec || spec.kind !== "boolean" || spec.source !== layer.parser) continue;
      const value = parseScanBoolean(line.slice(separator + 1));
      if (value !== undefined) values.set(spec.code, value);
    }
  }
  return values;
}

export function usesSaveFolder(files: readonly { path: string; text: string }[]): boolean {
  return booleanSettings(files).get("UseSaveFolder") ?? false;
}

export function scanPolicyFromFiles(files: readonly ProviderFile[]): ScanPolicy {
  const values = booleanSettings(files);
  return {
    searchSubdirectory: values.get("SearchSubdirectory") ?? false,
    sortWithFilename: values.get("SortWithFilename") ?? false,
  };
}

function parseScanBoolean(value: string): boolean | undefined {
  const trimmed = trimScanBoolean(value);
  switch (asciiUppercase(trimmed)) {
    case "YES":
    case "TRUE":
      return true;
    case "NO":
    case "FALSE":
      return false;
  }
  if (trimmed === "前") return true;
  if (trimmed === "後") return false;
  if (!/^[+-]?\d+$/.test(trimmed)) return undefined;
  try {
    const parsed = BigInt(trimmed);
    return parsed >= -2147483648n && parsed <= 2147483647n ? parsed !== 0n : undefined;
  } catch {
    return undefined;
  }
}

function asciiUppercase(value: string): string {
  return value.replace(/[a-z]/g, (character) => character.toUpperCase());
}

function trimScanBoolean(value: string): string {
  let start = 0;
  let end = value.length;
  while (start < end && isScanWhitespace(value.charCodeAt(start))) start += 1;
  while (end > start && isScanWhitespace(value.charCodeAt(end - 1))) end -= 1;
  return value.slice(start, end);
}

function isScanWhitespace(code: number): boolean {
  return code === 0x0009 || code === 0x000a || code === 0x000b || code === 0x000c ||
    code === 0x000d || code === 0x0020 || code === 0x0085 || code === 0x00a0 ||
    code === 0x1680 || (code >= 0x2000 && code <= 0x200a) || code === 0x2028 ||
    code === 0x2029 || code === 0x202f || code === 0x205f || code === 0x3000;
}

export function scanPolicyAllowsPath(path: string, policy: ScanPolicy, hasStandardRoots: boolean): boolean {
  if (isProjectExtensionPath(path)) return false;
  if (isRuntimeConfigFile(path) || policy.searchSubdirectory) return true;
  const parts = normalizeScanPath(path).split("/");
  if (parts.length <= 1) return true;
  if (!hasStandardRoots) return false;
  const root = parts[0]?.toLowerCase();
  const extension = projectExtension(path);
  if (root === "erb") return parts.length <= 2 || extension === "erd";
  if (root === "csv") {
    return parts.length <= 2 || (extension === "csv" && /^varext/i.test(parts.at(-1) ?? ""));
  }
  return false;
}

export function scanIncludesFile(path: string, policy: ScanPolicy, hasStandardRoots: boolean): boolean {
  const normalized = normalizeScanPath(path);
  if (!isRuntimeConfigFile(path) && hasStandardRoots && normalized.includes("/") && !/^(?:erb|csv)\//i.test(normalized)) return false;
  return scanPolicyAllowsPath(path, policy, hasStandardRoots);
}
