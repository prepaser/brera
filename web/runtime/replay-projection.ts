import type { HostRequest, HostResponse, OutputOp } from "./protocol.js";

const REPLAY_FINGERPRINT_VERSION = 1;
const REPLAY_HOST_TRACE_VERSION = 1;

const requestFields: Record<HostRequest["kind"], readonly string[]> = {
  "readFile": ["path"],
  "listFiles": ["path", "recursive"],
  "directoryExists": ["path"],
  "fileExists": ["path"],
  "writeFile": ["path", "data"],
  "deleteFile": ["path"],
  "readSaveData": ["path"],
  "readSaveHeader": ["path"],
  "readGlobalData": ["path"],
  "readDataFile": ["path", "fileType"],
  "writeDataFile": ["path", "fileType", "document", "binary", "compressed", "utf8"],
  "writeSaveData": ["path", "document", "binary", "compressed", "utf8"],
  "clock": [],
  "memoryUsage": [],
  "timePoint": [],
  "displayLine": ["index"],
  "htmlDisplayLine": ["index"],
  "htmlPopPrinting": [],
  "htmlLayout": ["html", "operation", "argument", "focusColor"],
  "outputLog": ["path", "hideInfo", "title", "version"],
  "lineString": ["pattern"],
  "clientSize": ["dimension"],
  "activeState": [],
  "keyState": ["keyCode", "triggered"],
  "mousePosition": ["dimension"],
  "hoveredButton": [],
  "textBox": ["command", "text"],
  "textBoxPosition": ["x", "y", "width"],
  "fontAvailable": ["name"],
  "spriteCreated": ["name", "retainedSprites", "animationOnly"],
  "spriteState": ["name", "property"],
  "timer": ["milliseconds"],
  "updateCheck": ["url", "version"],
  "audio": ["command", "path", "value"],
  "setBackgroundImage": ["name", "depth", "opacity"],
  "removeBackgroundImage": ["name"],
  "clearBackgroundImage": [],
  "graphics": ["command", "arguments", "spriteIdentity", "selectedSpriteIdentity", "retainedSprites"],
  "asyncStart": ["function", "arguments"],
  "asyncStatus": ["handle"],
  "asyncWait": ["handle", "timeoutMs"],
  "asyncCancel": ["handle"],
  "asyncRelease": ["handle"],
  "asyncError": ["handle"],
  "sharedMemoryAvailable": [],
  "sharedMemoryAllocate": ["size", "elementType"],
  "sharedMemorySize": ["handle"],
  "sharedMemoryFree": ["handle"],
  "sharedMemoryRead": ["handle", "index", "raw"],
  "sharedMemoryWrite": ["handle", "index", "value", "raw"],
  "sharedMemoryAdd": ["handle", "index", "value"],
  "sharedMemoryCompareExchange": ["handle", "index", "expected", "value"],
};

const responseFields: Record<HostResponse["type"], readonly string[]> = {
  "unit": [],
  "integer": ["value"],
  "spriteCreated": ["value", "generation"],
  "integers": ["values"],
  "file": ["data"],
  "paths": ["paths", "found"],
  "saveData": ["document"],
  "clock": ["packed", "text", "milliseconds"],
  "text": ["value"],
  "htmlLayout": ["integer", "strings"],
  "asyncTask": ["status", "value", "error", "timedOut"],
  "error": ["message"],
};

function canonical(value: unknown): unknown {
  if (value instanceof Map) throw new TypeError("Map values are not supported in MessagePack packets");
  if (value instanceof Date) return new Date(value.getTime());
  if (value instanceof ArrayBuffer) return new Uint8Array(value).slice();
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice();
  if (Array.isArray(value)) return value.map(canonical);
  if (value !== null && typeof value === "object") {
    const record = value as Record<string, unknown>;
    const keys = Object.keys(record);
    if (Object.getPrototypeOf(value) === Object.prototype) keys.sort();
    return Object.fromEntries(keys.map((key) => [key, canonical(record[key])]));
  }
  return value;
}

function fields(value: unknown, names: readonly string[]): unknown {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return canonical(value);
  const source = value as Record<string, unknown>;
  const result: Record<string, unknown> = {};
  for (const name of names) if (source[name] !== undefined) result[name] = canonical(source[name]);
  return result;
}

function runtimeValue(value: unknown): unknown {
  return fields(value, ["type", "value"]);
}

function savePayload(value: unknown): unknown {
  if (value === null || typeof value !== "object") return canonical(value);
  const source = value as Record<string, unknown>;
  let payload = source.value;
  if (source.type === "intArray" || source.type === "stringArray") {
    return { type: source.type, value: fields(payload, ["dimensions", "values"]) };
  } else if (source.type === "sparseIntArray" || source.type === "sparseStringArray") {
    const sparse = payload as Record<string, unknown>;
    const selected: Record<string, unknown> = {};
    for (const name of ["default", "defaultRanges", "dimensions", "values"]) {
      const item = sparse[name];
      if (item === undefined) continue;
      selected[name] = name === "defaultRanges" && Array.isArray(item)
        ? item.map((range) => fields(range, ["dimensions", "value"]))
        : canonical(item);
    }
    return { type: source.type, value: selected };
  } else if (source.type === "legacyIntArray") {
    const legacy = payload as Record<string, unknown>;
    const selected: Record<string, unknown> = {};
    for (const name of ["dimensions", "rows"]) {
      const item = legacy[name];
      if (item === undefined) continue;
      selected[name] = name === "rows" && Array.isArray(item)
        ? item.map((row) => Array.isArray(row) ? row.map((entry) => fields(entry, ["coordinates", "values"])) : canonical(row))
        : canonical(item);
    }
    return { type: source.type, value: selected };
  } else if (source.type === "dataTable") {
    return { type: source.type, value: fields(payload, ["data", "schema"]) };
  }
  return { type: source.type, value: canonical(payload) };
}

function saveDocument(value: unknown): unknown {
  if (value === null || typeof value !== "object") return canonical(value);
  const source = value as Record<string, unknown>;
  const result = fields(source, ["legacyText", "userCharacterVariables", "code", "version", "description"]) as Record<string, unknown>;
  const entry = (item: unknown): unknown => {
    if (item === null || typeof item !== "object") return canonical(item);
    const saved = item as Record<string, unknown>;
    return { key: saved.key, value: savePayload(saved.value) };
  };
  if (Array.isArray(source.characters)) result.characters = source.characters.map((character) => Array.isArray(character) ? character.map(entry) : canonical(character));
  if (Array.isArray(source.variables)) result.variables = source.variables.map(entry);
  return result;
}

function select(value: object, tag: string, fields: readonly string[]): Record<string, unknown> {
  const source = value as Record<string, unknown>;
  const selected: Record<string, unknown> = { [tag]: source[tag] };
  for (const field of fields) {
    if (source[field] === undefined) continue;
    const kind = source[tag];
    if (field === "document") selected[field] = saveDocument(source[field]);
    else if (field === "arguments" && Array.isArray(source[field])) selected[field] = (source[field] as unknown[]).map(runtimeValue);
    else if (tag === "type" && kind === "asyncTask" && field === "value") selected[field] = runtimeValue(source[field]);
    else selected[field] = canonical(source[field]);
  }
  return selected;
}

const bundleFields = [
  "characterTemplates", "dataFiles", "debugMode", "extendedData", "gamebaseVersionDefined",
  "hotkeySource", "indexNames", "initialVariables", "profile", "projectConfig", "renames", "sources",
] as const;
const sourceFields = ["layer", "path", "text"] as const;
const variableFields = ["dimensions", "forbidden", "indices", "name", "value"] as const;
const configFields = [
  "allowLongInputByMouse", "backgroundColor", "barChar1", "barChar2", "comAbleDefault", "drawLineString",
  "eastAsianLanguage", "expLevels", "focusColor", "fontName", "foregroundColor", "loadLabel", "maxShopItem",
  "moneyFirst", "moneyLabel", "palamLevels", "pbandDefault", "relationDefault", "spCharacters", "stainDefault",
  "systemSaveInBinary", "systemSaveInUtf8", "timeupLabel", "titleMenuString0", "titleMenuString1", "useErd",
  "useRename", "useReplace", "useSaveFolder", "validExtensions", "varsizeErd",
] as const;
const extendedFields = [
  "globalDataTables", "globalMaps", "globalXmls", "saveDataTables", "saveMaps", "saveXmls",
  "staticDataTables", "staticMaps", "staticXmls",
] as const;

function projectFields(value: unknown, names: readonly string[]): unknown {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return canonical(value);
  const source = value as Record<string, unknown>;
  const result: Record<string, unknown> = {};
  for (const name of names) if (Object.hasOwn(source, name)) result[name] = canonical(source[name]);
  return result;
}

function projectBundle(value: unknown): unknown {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return canonical(value);
  const source = value as Record<string, unknown>;
  const projectVariable = (item: unknown): unknown => {
    const variable = projectFields(item, variableFields) as Record<string, unknown>;
    if (variable !== null && typeof variable === "object" && variable.value !== undefined) variable.value = projectFields(variable.value, ["type", "value"]);
    return variable;
  };
  const projectCharacter = (item: unknown): unknown => {
    if (item === null || typeof item !== "object" || Array.isArray(item)) return canonical(item);
    const character = item as Record<string, unknown>;
    const result: Record<string, unknown> = {};
    for (const name of ["csvNo", "no", "special", "values"]) {
      const field = character[name];
      if (!Object.hasOwn(character, name)) continue;
      result[name] = name === "values" && Array.isArray(field) ? field.map(projectVariable) : canonical(field);
    }
    return result;
  };
  const result: Record<string, unknown> = {};
  for (const name of bundleFields) {
    const field = source[name];
    if (!Object.hasOwn(source, name)) continue;
    if ((name === "sources" || name === "dataFiles") && Array.isArray(field)) {
      result[name] = field.map((item) => projectFields(item, sourceFields));
    } else if (name === "hotkeySource") {
      result[name] = projectFields(field, sourceFields);
    } else if (name === "initialVariables" && Array.isArray(field)) {
      result[name] = field.map(projectVariable);
    } else if (name === "characterTemplates" && Array.isArray(field)) {
      result[name] = field.map(projectCharacter);
    } else if (name === "renames" && Array.isArray(field)) {
      result[name] = field.map((item) => projectFields(item, ["key", "value"]));
    } else if (name === "indexNames" && Array.isArray(field)) {
      result[name] = field.map((item) => projectFields(item, ["dimension", "index", "name", "source", "variable"]));
    } else if (name === "projectConfig") {
      result[name] = projectFields(field, configFields);
    } else if (name === "extendedData") {
      result[name] = projectFields(field, extendedFields);
    } else {
      result[name] = canonical(field);
    }
  }
  return result;
}

export function replayProjectIdentity(bundle: unknown, resources: string, extensions: unknown): unknown {
  const projectedExtensions = Array.isArray(extensions)
    ? extensions.map((item) => fields(item, ["id", "packagePath", "priority"]))
    : canonical(extensions);
  return { version: REPLAY_FINGERPRINT_VERSION, bundle: projectBundle(bundle), resources, extensions: projectedExtensions };
}

const outputFields: Record<OutputOp["op"], readonly string[]> = {
  column: ["cells", "length", "padding", "right"],
  text: ["text"], plainText: ["text"], debugText: ["text"], debugNewline: [], debugClear: [],
  singleLine: ["text"], newline: [], clear: ["lines"], redraw: ["mode"], color: ["rgb"],
  background: ["rgb"], surfaceBackground: ["rgb"], rule: ["pattern"], button: ["label", "value"],
  buttonGroup: ["value"], breakButton: [], buttonColor: ["rgb"], reuse: ["text"], font: ["name"],
  style: ["bits"], alignment: ["value"], noBreak: ["enabled"], position: ["x"],
  image: ["source", "buttonSource", "mappingSource", "height", "heightPx", "width", "widthPx", "y", "yPx", "alt", "value"],
  space: ["width", "widthPx"],
  rectangle: ["x", "xPx", "y", "yPx", "width", "widthPx", "height", "heightPx", "color", "buttonColor", "alt", "value"],
  division: ["x", "xPx", "y", "yPx", "width", "widthPx", "height", "heightPx", "depth", "color", "relative", "margin", "marginPx", "padding", "paddingPx", "border", "borderPx", "radius", "radiusPx", "borderColors", "head", "ops"],
  htmlIsland: ["ops"], htmlIslandClear: [],
  tooltip: ["content", "image", "custom", "foreground", "background", "delay", "duration", "font", "fontSize", "format"],
};

export function replayOutput(op: OutputOp): unknown {
  const source = op as unknown as Record<string, unknown>;
  const result: Record<string, unknown> = { op: op.op };
  for (const name of outputFields[op.op]) {
    const value = source[name];
    if (value === undefined) continue;
    if (name === "ops" && Array.isArray(value)) result[name] = value.map(replayOutput);
    else if (name === "value" && value !== null && typeof value === "object") result[name] = runtimeValue(value);
    else result[name] = value;
  }
  return result;
}

export function replayHostExchange(request: HostRequest, response: HostResponse): unknown {
  return [REPLAY_HOST_TRACE_VERSION, select(request, "kind", requestFields[request.kind]), select(response, "type", responseFields[response.type])];
}
