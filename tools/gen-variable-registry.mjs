#!/usr/bin/env node

import { readFile } from "node:fs/promises";
import { publishGeneratedFiles } from "./generator-output.mjs";

const path = "spec/variables.json";
const registry = JSON.parse(await readFile(path, "utf8"));
if (registry.version !== 1 || !Array.isArray(registry.variables)) {
  throw new Error("invalid variable registry");
}
if (!Array.isArray(registry.enumerationOrder)) {
  throw new Error("invalid variable enumeration order");
}

const required = [
  "name",
  "string",
  "character",
  "constant",
  "global",
  "reference",
  "saveData",
  "dynamic",
  "computed",
  "canForbid",
  "defaultInt",
  "dimensions",
];
const names = new Set();
for (const variable of registry.variables) {
  for (const field of required) {
    if (!(field in variable)) throw new Error(`${variable.name ?? "<unnamed>"}: missing ${field}`);
  }
  if (!/^(?:[A-Z]|__)[A-Z0-9_]*$/.test(variable.name)) {
    throw new Error(`invalid variable name ${String(variable.name)}`);
  }
  if (names.has(variable.name)) throw new Error(`duplicate variable ${variable.name}`);
  if (!Array.isArray(variable.dimensions) || variable.dimensions.some((size) => !Number.isInteger(size) || size < 1)) {
    throw new Error(`${variable.name}: invalid dimensions`);
  }
  names.add(variable.name);
}
const enumerationNames = new Set();
for (const name of registry.enumerationOrder) {
  if (typeof name !== "string" || !names.has(name)) {
    throw new Error(`invalid enumerable variable ${String(name)}`);
  }
  if (enumerationNames.has(name)) throw new Error(`duplicate enumerable variable ${name}`);
  enumerationNames.add(name);
}

registry.variables.sort((left, right) => left.name < right.name ? -1 : left.name > right.name ? 1 : 0);
await publishGeneratedFiles([{ path, content: `${JSON.stringify(registry, null, 2)}\n` }]);
console.log(`validated ${registry.variables.length} variable entries`);
