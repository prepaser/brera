import type { ProgramBundle, ProjectDataFile } from "./protocol.js";

export interface ExtensionManifest {
  apiVersion: 1;
  id: string;
  name: string;
  description?: string;
  targets: string[];
  priority: number;
  enabled: boolean;
  version?: string;
  dependencies?: Record<string, string>;
  conflicts?: string[];
  gameVersion?: string;
  targetCodes?: string[];
}

const MANIFEST_CONTROL = /\p{Cc}/u;
const VERSION = /^\d+(?:\.\d+)*$/u;
const INTEGER = /^[+-]?\d+$/u;

function wellFormedUnicode(value: string): boolean {
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = value.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) return false;
      index += 1;
    } else if (code >= 0xdc00 && code <= 0xdfff) return false;
  }
  return true;
}

function manifestText(value: unknown, field: string, required = true): string {
  if (typeof value !== "string") throw new Error(`extension ${field} must be a string`);
  if (MANIFEST_CONTROL.test(value)) throw new Error(`extension ${field} cannot contain control characters`);
  if (!wellFormedUnicode(value)) throw new Error(`extension ${field} must contain well-formed Unicode`);
  const text = value.trim();
  if (!text && required) {
    throw new Error(field === "id" ? "extension id is required" : `extension ${field} must be non-empty strings`);
  }
  if (!text) throw new Error(`extension ${field} cannot be empty`);
  return text;
}

function manifestId(value: unknown, field: string): string {
  const id = manifestText(value, field);
  if (/[\\/]/u.test(id) || id === "." || id === "..") {
    throw new Error(`extension ${field} cannot contain path separators`);
  }
  return id;
}

type Comparison = { operator: string; version: string };

function parseRange(value: unknown, field: string, integer = false): { source: string; parts: Comparison[] } {
  const source = manifestText(value, field);
  if (source === "*") return { source, parts: [] };
  const parts = source.split(/\s+/u).map((part) => {
    const match = /^(<=|>=|<|>|=)?(.+)$/u.exec(part);
    const version = match?.[2] ?? "";
    if (!(integer ? INTEGER : VERSION).test(version)) throw new Error(`invalid extension ${field}: ${source}`);
    return { operator: match?.[1] ?? "=", version };
  });
  return { source, parts };
}

function compareVersions(left: string, right: string): number {
  const a = left.split(".").map(BigInt);
  const b = right.split(".").map(BigInt);
  for (let index = 0; index < Math.max(a.length, b.length); index += 1) {
    const x = a[index] ?? 0n;
    const y = b[index] ?? 0n;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

function satisfies(version: string, range: string, field: string, integer = false): boolean {
  return parseRange(range, field, integer).parts.every(({ operator, version: expected }) => {
    const compared = compareVersions(version, expected);
    switch (operator) {
      case "<": return compared < 0;
      case "<=": return compared <= 0;
      case ">": return compared > 0;
      case ">=": return compared >= 0;
      default: return compared === 0;
    }
  });
}

function textArray(value: unknown, field: string): string[] {
  if (!Array.isArray(value)) throw new Error(`extension ${field} must be an array`);
  return value.map((item) => manifestText(item, field));
}

export function parseExtensionManifest(
  text: string,
  override: { enabled?: boolean; priority?: number; includeDisabledDetails?: boolean } = {},
): ExtensionManifest {
  const value: unknown = JSON.parse(text);
  if (!value || typeof value !== "object") throw new Error("invalid extension manifest");
  const raw = value as Record<string, unknown>;
  const declaredEnabled = raw.enabled === undefined ? true : raw.enabled;
  if (typeof declaredEnabled !== "boolean") throw new Error("extension enabled must be a boolean");
  const enabled = override.enabled ?? declaredEnabled;
  const id = manifestId(raw.id, "id");
  if (!enabled) {
    const disabled: ExtensionManifest = { apiVersion: 1, id, name: id, targets: ["*"], priority: 100, enabled };
    if (override.includeDisabledDetails) {
      for (const field of ["name", "description"] as const) {
        if (typeof raw[field] === "string") {
          try { disabled[field] = manifestText(raw[field], field, false); } catch {}
        }
      }
      if (typeof raw.priority === "number" && Number.isInteger(raw.priority) && raw.priority >= -0x8000_0000 && raw.priority <= 0x7fff_ffff) {
        disabled.priority = raw.priority;
      }
      if (typeof raw.version === "string" && VERSION.test(raw.version)) disabled.version = raw.version;
      if (override.priority !== undefined) {
        if (!Number.isInteger(override.priority) || override.priority < -0x8000_0000 || override.priority > 0x7fff_ffff) {
          throw new Error("extension priority must be a signed 32-bit integer");
        }
        disabled.priority = override.priority;
      }
    }
    return disabled;
  }
  if (raw.apiVersion !== 1) throw new Error(`extension API ${String(raw.apiVersion)} is unsupported; expected 1`);
  const targets = raw.targets === undefined ? ["*"] : textArray(raw.targets, "targets");
  const priority = override.priority !== undefined ? override.priority : raw.priority === undefined ? 100 : raw.priority;
  if (typeof priority !== "number" || !Number.isInteger(priority) || priority < -0x8000_0000 || priority > 0x7fff_ffff) {
    throw new Error("extension priority must be a signed 32-bit integer");
  }
  const name = raw.name === undefined ? id : manifestText(raw.name, "name", false);
  const manifest: ExtensionManifest = { apiVersion: 1, id, name, targets, priority, enabled };
  if (raw.description !== undefined) manifest.description = manifestText(raw.description, "description", false);
  if (raw.version !== undefined) {
    const version = manifestText(raw.version, "version");
    if (!VERSION.test(version)) throw new Error(`invalid extension version: ${version}`);
    manifest.version = version;
  }
  if (raw.dependencies !== undefined) {
    if (!raw.dependencies || typeof raw.dependencies !== "object" || Array.isArray(raw.dependencies)) {
      throw new Error("extension dependencies must be an object");
    }
    const dependencies: Record<string, string> = Object.create(null) as Record<string, string>;
    const names = new Set<string>();
    for (const [key, range] of Object.entries(raw.dependencies)) {
      const dependency = manifestId(key, "dependency id");
      if (names.has(dependency.toLowerCase())) throw new Error(`duplicate extension dependency: ${dependency}`);
      names.add(dependency.toLowerCase());
      dependencies[dependency] = parseRange(range, `dependency ${dependency}`).source;
    }
    manifest.dependencies = dependencies;
  }
  if (raw.conflicts !== undefined) manifest.conflicts = textArray(raw.conflicts, "conflicts").map((value) => manifestId(value, "conflict id"));
  if (raw.gameVersion !== undefined) manifest.gameVersion = parseRange(raw.gameVersion, "gameVersion", true).source;
  if (raw.targetCodes !== undefined) {
    manifest.targetCodes = textArray(raw.targetCodes, "targetCodes").map((code) => {
      if (!INTEGER.test(code) || gameBaseInteger(code) === undefined) throw new Error(`invalid extension target code: ${code}`);
      return BigInt(code).toString();
    });
  }
  return manifest;
}

function gameBaseInteger(value: string): string | undefined {
  const match = /^[+-]?\d+/u.exec(value);
  if (!match) return undefined;
  try {
    const parsed = BigInt(match[0]);
    if (parsed < -(1n << 63n) || parsed > (1n << 63n) - 1n) return undefined;
    return parsed.toString();
  } catch {
    return undefined;
  }
}

function compareUtf8(left: string, right: string): number {
  const a = new TextEncoder().encode(left);
  const b = new TextEncoder().encode(right);
  for (let index = 0; index < Math.min(a.length, b.length); index += 1) {
    const difference = a[index]! - b[index]!;
    if (difference !== 0) return difference;
  }
  const difference = a.length - b.length;
  if (difference) return difference;
  for (let index = 0; index < Math.min(left.length, right.length); index += 1) {
    const result = left.charCodeAt(index) - right.charCodeAt(index);
    if (result) return result;
  }
  return left.length - right.length;
}

function gameBase(project: ProgramBundle): { code?: string; codeDefined?: boolean; title?: string; version?: string } {
  const files = (project.dataFiles ?? []).map((file: ProjectDataFile, index) => ({ file, index }))
    .sort((a, b) => (a.file.layer ?? 0) - (b.file.layer ?? 0) ||
      compareUtf8(a.file.path.toLowerCase(), b.file.path.toLowerCase()) || a.index - b.index);
  let result: { code?: string; codeDefined?: boolean; title?: string; version?: string } = {};
  for (const { file } of files) {
    if (file.path.split(/[\\/]/u).at(-1)?.toLowerCase() !== "gamebase.csv") continue;
    result = { code: "0", title: "" };
    for (const raw of file.text.replace(/\r\n?/gu, "\n").split("\n")) {
      const line = raw.replace(/^\uFEFF+/u, "").trim();
      if (!line || line.startsWith(";")) continue;
      const comma = line.indexOf(",");
      if (comma < 0) continue;
      const key = line.slice(0, comma).trim();
      const value = line.slice(comma + 1).split(",", 1)[0]?.trim() ?? "";
      if (key === "コード") {
        const code = gameBaseInteger(value);
        if (code !== undefined) {
          result.code = code;
          result.codeDefined = true;
        }
      }
      else if (key === "タイトル") result.title = value;
      else if (key === "バージョン") {
        const version = gameBaseInteger(value);
        if (version === undefined) delete result.version;
        else result.version = version;
      }
    }
  }
  return result;
}

export function extensionTargetValues(project: ProgramBundle, folderName: string): string[] {
  const { code, title } = gameBase(project);
  const values = [code, title].filter((value): value is string => Boolean(value));
  if (folderName.trim()) values.push(folderName.trim());
  return values;
}

export function extensionTargetsMatch(manifest: Pick<ExtensionManifest, "targets">, project: ProgramBundle, folderName: string): boolean {
  const values = extensionTargetValues(project, folderName).map((value) => value.toLowerCase());
  return manifest.targets.some((target) => target === "*" || values.some((value) => value.includes(target.toLowerCase())));
}

export function assertExtensionTarget(manifest: ExtensionManifest, project: ProgramBundle, folderName: string): void {
  if (!extensionTargetsMatch(manifest, project, folderName)) {
    const values = extensionTargetValues(project, folderName);
    throw new ExtensionConfigurationError(`Extension ${manifest.name} does not target this project${values.length ? ` (${values.join(", ")})` : ""}`);
  }
  const { code, codeDefined, version } = gameBase(project);
  if (manifest.targetCodes && (!codeDefined || !code || !manifest.targetCodes.includes(code))) {
    throw new ExtensionConfigurationError(`Extension ${manifest.name} requires game code ${manifest.targetCodes.join(", ")}; found ${codeDefined ? code : "none"}`);
  }
  if (manifest.gameVersion && (version === undefined || !satisfies(version, manifest.gameVersion, "gameVersion", true))) {
    throw new ExtensionConfigurationError(`Extension ${manifest.name} requires game version ${manifest.gameVersion}; found ${version ?? "none"}`);
  }
}

export class ExtensionConfigurationError extends Error {}

export function validateExtensionSet(manifests: readonly ExtensionManifest[]): void {
  const active = manifests.filter((manifest) => manifest.enabled);
  const byId = new Map<string, { manifest: ExtensionManifest; index: number }>();
  active.forEach((manifest, index) => {
    const key = manifest.id.toLowerCase();
    if (byId.has(key)) throw new ExtensionConfigurationError(`duplicate extension id: ${manifest.id}`);
    byId.set(key, { manifest, index });
  });
  for (const manifest of active) {
    for (const conflict of manifest.conflicts ?? []) {
      const other = byId.get(conflict.toLowerCase());
      if (other) throw new ExtensionConfigurationError(`Extension ${manifest.name} conflicts with ${other.manifest.name}`);
    }
    for (const [id, range] of Object.entries(manifest.dependencies ?? {})) {
      const dependency = byId.get(id.toLowerCase());
      if (!dependency) throw new ExtensionConfigurationError(`Extension ${manifest.name} requires ${id} ${range}`);
      if (range !== "*" && (!dependency.manifest.version || !satisfies(dependency.manifest.version, range, `dependency ${id}`))) {
        throw new ExtensionConfigurationError(`Extension ${manifest.name} requires ${id} ${range}; found ${dependency.manifest.version ?? "no version"}`);
      }
    }
  }
  const visiting = new Set<string>();
  const visited = new Set<string>();
  const visit = (manifest: ExtensionManifest): void => {
    const key = manifest.id.toLowerCase();
    if (visiting.has(key)) throw new ExtensionConfigurationError(`Extension dependency cycle includes ${manifest.id}`);
    if (visited.has(key)) return;
    visiting.add(key);
    for (const id of Object.keys(manifest.dependencies ?? {})) visit(byId.get(id.toLowerCase())!.manifest);
    visiting.delete(key);
    visited.add(key);
  };
  for (const manifest of active) visit(manifest);
  for (const [index, manifest] of active.entries()) {
    for (const id of Object.keys(manifest.dependencies ?? {})) {
      if (byId.get(id.toLowerCase())!.index >= index) {
        throw new ExtensionConfigurationError(`Extension ${manifest.name} requires ${id} to load first; adjust priorities`);
      }
    }
  }
}
