export function validateRuntimeConfig(registry) {
  validateRuntimeConfigLayers(registry.layers);
  const entries = registry.settings;
  if (!Array.isArray(entries) || entries.length === 0) {
    throw new Error("runtime-config: empty registry");
  }
  const aliases = new Map();
  const codes = new Set();
  const kinds = new Set([
    "boolean",
    "integer",
    "color",
    "string",
    "enum",
    "stringList",
    "integerList",
  ]);
  for (const entry of entries) {
    if (
      !entry ||
      !/^[A-Za-z][A-Za-z0-9_]*$/.test(entry.code) ||
      typeof entry.japanese !== "string" ||
      !entry.japanese.trim() ||
      typeof entry.english !== "string" ||
      !entry.english.trim() ||
      !kinds.has(entry.kind) ||
      !["config", "replace", "debug"].includes(entry.source) ||
      !validDefault(entry.kind, entry.default)
    ) {
      throw new Error(`runtime-config: invalid entry ${JSON.stringify(entry)}`);
    }
    if (codes.has(entry.code)) throw new Error(`runtime-config: duplicate code ${entry.code}`);
    codes.add(entry.code);
    for (const alias of [entry.code, entry.japanese, entry.english]) {
      const key = alias.toUpperCase();
      const owner = aliases.get(key);
      if (owner && owner !== entry.code) {
        throw new Error(`runtime-config: duplicate alias ${alias}`);
      }
      aliases.set(key, entry.code);
    }
  }
}

function validDefault(kind, value) {
  switch (kind) {
    case "boolean":
      return value === 0 || value === 1;
    case "integer":
      return Number.isSafeInteger(value);
    case "color":
      return Number.isSafeInteger(value) && value >= 0 && value <= 0xffffff;
    case "string":
    case "enum":
    case "stringList":
      return typeof value === "string";
    case "integerList":
      return (
        typeof value === "string" &&
        (value === "" || value.split(",").every((part) => /^-?\d+$/.test(part.trim())))
      );
    default:
      return false;
  }
}

function validateRuntimeConfigLayers(layers) {
  const expected = [
    ["_default.config", "csv/_default.config", "default.config", "csv/default.config", "config"],
    ["emuera.config", "emuera.config", undefined, undefined, "config"],
    ["_fixed.config", "csv/_fixed.config", "fixed.config", "csv/fixed.config", "config"],
    ["debug.config", "debug/debug.config", undefined, undefined, "debug"],
  ];
  if (!Array.isArray(layers) || layers.length !== expected.length) {
    throw new Error("runtime-config: expected 4 canonical layers");
  }
  for (const [rank, [filename, path, fallbackFilename, fallbackPath, parser]] of expected.entries()) {
    const layer = layers[rank];
    if (
      layer?.filename !== filename ||
      layer.path !== path ||
      layer.fallbackFilename !== fallbackFilename ||
      layer.fallbackPath !== fallbackPath ||
      layer.rank !== rank ||
      layer.parser !== parser
    ) {
      throw new Error(`runtime-config: invalid layer ${JSON.stringify(layer)}`);
    }
  }
}
