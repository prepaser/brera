#!/usr/bin/env node

import { readFile } from "node:fs/promises";
import { validateRuntimeConfig } from "./runtime-config-validation.mjs";

const syntax = JSON.parse(await readFile("spec/syntax.json", "utf8"));
const compatibility = JSON.parse(await readFile("spec/compatibility.json", "utf8"));
const project = JSON.parse(await readFile("spec/project-data.json", "utf8"));
const runtimeConfig = JSON.parse(await readFile("spec/runtime-config.json", "utf8"));
const variables = JSON.parse(await readFile("spec/variables.json", "utf8"));
validateCompatibility(compatibility);
validateRoot(syntax, "syntax");
validateRoot(project, "project-data");
validateRoot(runtimeConfig, "runtime-config");
validateNamed(syntax.directives, "syntax directive");
validateNamed(syntax.declarationAttributes, "declaration attribute");
validateDeclarationRules(syntax.declarationAttributes, syntax.declarationLimits);
validatePreprocessorControls(syntax.preprocessorControls);
validateMacroDirectives(syntax.macroDirectives);
validateOperators(syntax.operators);
validateProjectLoadPhases(project.loadPhases);
validateFormats(project.formats, new Set(variables.variables.map(({ name }) => name)));
validateRuntimeConfig(runtimeConfig);

console.log(
  `validated language registries: ${syntax.directives.length} directives, ` +
    `${syntax.declarationAttributes.length} attributes, ` +
    `${syntax.preprocessorControls.length} preprocessor controls, ` +
    `${syntax.macroDirectives.length} macro directives, ${syntax.operators.length} operators, ` +
    `${project.formats.length} project formats, ${runtimeConfig.settings.length} runtime settings`,
);

function validateRoot(value, name) {
  if (!value || value.version !== 1 || value.profile !== compatibility.defaultProfile) {
    throw new Error(`${name}: expected emuee registry`);
  }
}

function validatePreprocessorControls(entries) {
  validateNamed(entries, "preprocessor control");
  const kinds = new Set([
    "conditionalElse",
    "conditionalEnd",
    "macroConditional",
    "macroElseIf",
    "debugConditional",
    "releaseConditional",
    "skipEnd",
    "skipStart",
  ]);
  for (const entry of entries) {
    if (!kinds.has(entry.kind) || !["none", "macroName"].includes(entry.argument)) {
      throw new Error(`preprocessor control ${entry.name}: invalid shape`);
    }
  }
}

function validateMacroDirectives(entries) {
  validateNamed(entries, "macro directive");
  for (const entry of entries) {
    if (entry.source !== "erh") {
      throw new Error(`macro directive ${entry.name}: invalid source`);
    }
  }
}

function validateDeclarationRules(entries, limits) {
  const names = new Set(entries.map(({ name }) => name));
  for (const entry of entries) {
    if (
      !Array.isArray(entry.scopes) ||
      entry.scopes.length === 0 ||
      entry.scopes.some((scope) => !["global", "function"].includes(scope)) ||
      new Set(entry.scopes).size !== entry.scopes.length ||
      !Array.isArray(entry.conflicts) ||
      entry.conflicts.some((name) => !names.has(name) || name === entry.name)
    ) {
      throw new Error(`declaration attribute ${entry.name}: invalid rules`);
    }
    for (const conflict of entry.conflicts) {
      const target = entries.find(({ name }) => name === conflict);
      if (!target.conflicts.includes(entry.name)) {
        throw new Error(`declaration conflict ${entry.name}/${conflict}: must be symmetric`);
      }
    }
  }
  if (
    !limits ||
    limits.minimumDimension !== 1 ||
    limits.maximumDimension !== 1_000_000 ||
    limits.maximumRank !== 3 ||
    limits.maximumCharacterRank !== 2 ||
    limits.maximumElements !== 1_000_000 ||
    limits.referencePlaceholder !== 0
  ) {
    throw new Error("declaration limits: invalid EmuEE rules");
  }
}

function validateCompatibility(value) {
  if (
    value?.version !== 1 ||
    value.defaultProfile !== "emuee" ||
    value.profiles?.length !== 1 ||
    value.profiles[0]?.id !== value.defaultProfile ||
    value.profiles[0]?.status !== "active" ||
    value.faultPolicy?.sourceSpan !== "required" ||
    value.faultPolicy?.recovery !== "halt"
  ) {
    throw new Error("compatibility: invalid active profile or fault policy");
  }
}

function validateNamed(entries, kind) {
  if (!Array.isArray(entries) || entries.length === 0) throw new Error(`${kind}: empty registry`);
  const names = new Set();
  let previous = "";
  for (const entry of entries) {
    if (!entry || !/^[A-Z][A-Z0-9_]*$/.test(entry.name)) {
      throw new Error(`${kind}: invalid name ${String(entry?.name)}`);
    }
    if (names.has(entry.name)) throw new Error(`${kind}: duplicate ${entry.name}`);
    if (entry.name < previous) throw new Error(`${kind}: registry must be sorted by name`);
    names.add(entry.name);
    previous = entry.name;
  }
}

function validateOperators(entries) {
  if (!Array.isArray(entries) || entries.length === 0) throw new Error("operator: empty registry");
  const tokens = new Set();
  for (const entry of entries) {
    if (
      !entry ||
      typeof entry.token !== "string" ||
      !Number.isInteger(entry.precedence) ||
      entry.precedence < 1 ||
      entry.associativity !== "left"
    ) {
      throw new Error(`operator: invalid entry ${JSON.stringify(entry)}`);
    }
    if (tokens.has(entry.token)) throw new Error(`operator: duplicate ${entry.token}`);
    tokens.add(entry.token);
  }
}

function validateFormats(entries, variables) {
  if (!Array.isArray(entries) || entries.length === 0) {
    throw new Error("project-data: empty format registry");
  }
  const ids = new Set();
  const exactMatches = new Set();
  let customCsv = 0;
  for (const entry of entries) {
    if (
      !entry ||
      !/^[a-z][a-z0-9-]*$/.test(entry.id) ||
      !Array.isArray(entry.matches) ||
      entry.matches.length === 0 ||
      entry.matches.some((value) => typeof value !== "string" || value.length === 0)
    ) {
      throw new Error(`project-data: invalid format ${JSON.stringify(entry)}`);
    }
    if (ids.has(entry.id)) throw new Error(`project-data: duplicate ${entry.id}`);
    for (const pattern of entry.matches) {
      const valid =
        pattern === "custom *.csv" ||
        /^\*\.[A-Za-z0-9]+$/.test(pattern) ||
        /^[^*]+\*[^*]+$/.test(pattern) ||
        !pattern.includes("*");
      if (!valid) throw new Error(`project-data ${entry.id}: invalid match ${pattern}`);
      if (pattern === "custom *.csv") customCsv += 1;
      if (!pattern.includes("*")) {
        const normalized = pattern.toUpperCase();
        if (exactMatches.has(normalized)) {
          throw new Error(`project-data: duplicate exact match ${pattern}`);
        }
        exactMatches.add(normalized);
      }
    }
    if (entry.id === "gamebase") validateGameBaseFields(entry, variables);
    if (entry.id === "variable-size") validateVariableSizeRelations(entry, variables);
    if (entry.id === "name-table") validateNameTables(entry, variables);
    if (entry.id === "character-template") validateCharacterFields(entry, entries, variables);
    if (entry.id === "extended-data") validateExtendedDataKeys(entry);
    ids.add(entry.id);
  }
  if (customCsv !== 1) throw new Error("project-data: expected one custom CSV fallback");
}

function validateProjectLoadPhases(phases) {
  const expected = [
    "validate",
    "config",
    "replace",
    "metadata",
    "aliases",
    "indices",
    "extended_data",
    "characters",
    "renames",
  ];
  if (!Array.isArray(phases) || phases.length !== expected.length) {
    throw new Error("project-data: expected 9 canonical load phases");
  }
  const completed = new Set();
  for (const [rank, phase] of phases.entries()) {
    if (
      phase?.id !== expected[rank] ||
      phase.rank !== rank ||
      !Array.isArray(phase.requires) ||
      phase.requires.some((dependency) => !completed.has(dependency))
    ) {
      throw new Error(`project-data: invalid load phase ${JSON.stringify(phase)}`);
    }
    completed.add(phase.id);
  }
}

function validateExtendedDataKeys(format) {
  if (!Array.isArray(format.keys) || format.keys.length !== 9) {
    throw new Error("project-data extended-data: expected 9 canonical keys");
  }
  const suffixes = new Map([
    ["map", "MAPS"],
    ["xml", "XMLS"],
    ["dataTable", "DTS"],
  ]);
  const names = new Set();
  for (const key of format.keys) {
    if (
      !key ||
      !["save", "global", "static"].includes(key.scope) ||
      !suffixes.has(key.resource) ||
      key.name !== `${key.scope.toUpperCase()}_${suffixes.get(key.resource)}` ||
      names.has(key.name)
    ) {
      throw new Error(`project-data extended-data: invalid key ${JSON.stringify(key)}`);
    }
    names.add(key.name);
  }
  for (const scope of ["SAVE", "GLOBAL", "STATIC"]) {
    for (const suffix of suffixes.values()) {
      if (!names.has(`${scope}_${suffix}`)) {
        throw new Error(`project-data extended-data: missing ${scope}_${suffix}`);
      }
    }
  }
}

function validateGameBaseFields(format, variables) {
  if (!Array.isArray(format.fields) || format.fields.length !== 13) {
    throw new Error("project-data gamebase: expected 13 canonical fields");
  }
  const labels = new Set();
  for (const field of format.fields) {
    const stringKind = ["string", "windowTitle", "runtimeVersion"].includes(field?.kind);
    if (
      !field ||
      !["integer", "string", "windowTitle", "runtimeVersion"].includes(field.kind) ||
      typeof field.label !== "string" ||
      field.label.length === 0 ||
      !Array.isArray(field.variables) ||
      field.variables.some((variable) => !variables.has(variable)) ||
      (stringKind ? typeof field.default !== "string" : !Number.isInteger(field.default)) ||
      (field.kind === "runtimeVersion" ? field.variables.length !== 0 : field.variables.length === 0)
    ) {
      throw new Error(`project-data gamebase: invalid field ${JSON.stringify(field)}`);
    }
    if (labels.has(field.label)) throw new Error(`project-data gamebase: duplicate ${field.label}`);
    labels.add(field.label);
  }
}

function validateVariableSizeRelations(format, variables) {
  if (!Array.isArray(format.relations) || format.relations.length !== 26) {
    throw new Error("project-data variable-size: expected 26 canonical relations");
  }
  const expectedKinds = new Map([
    ["pair", 23],
    ["item", 1],
    ["palam", 1],
    ["cdflag", 1],
  ]);
  const seen = new Set();
  for (const relation of format.relations) {
    const expectedCount = ["pair", "item"].includes(relation?.kind) ? 2 : 3;
    if (
      !relation ||
      !expectedKinds.has(relation.kind) ||
      !Array.isArray(relation.variables) ||
      relation.variables.length !== expectedCount ||
      relation.variables.some((variable) => !variables.has(variable))
    ) {
      throw new Error(`project-data variable-size: invalid relation ${JSON.stringify(relation)}`);
    }
    const key = relation.variables.join(":");
    if (new Set(relation.variables).size !== relation.variables.length || seen.has(key)) {
      throw new Error(`project-data variable-size: duplicate relation ${key}`);
    }
    seen.add(key);
    expectedKinds.set(relation.kind, expectedKinds.get(relation.kind) - 1);
  }
  for (const [kind, remaining] of expectedKinds) {
    if (remaining !== 0) {
      throw new Error(`project-data variable-size: expected count for ${kind}`);
    }
  }
  const special = new Map(
    format.relations
      .filter(({ kind }) => kind !== "pair")
      .map(({ kind, variables }) => [kind, variables.join(":")]),
  );
  for (const [kind, variables] of [
    ["item", "ITEMNAME:ITEMPRICE"],
    ["palam", "PALAM:JUEL:PALAMNAME"],
    ["cdflag", "CDFLAG:CDFLAGNAME1:CDFLAGNAME2"],
  ]) {
    if (special.get(kind) !== variables) {
      throw new Error(`project-data variable-size: invalid ${kind} relation`);
    }
  }
}

function validateCharacterFields(format, formats, variables) {
  if (!Array.isArray(format.fields) || format.fields.length !== 15) {
    throw new Error("project-data character-template: expected 15 canonical fields");
  }
  const nameTables = new Set(
    formats
      .find(({ id }) => id === "name-table")
      ?.tables.flatMap(({ nameVariable }) => (nameVariable ? [nameVariable] : [])) ?? [],
  );
  const aliases = new Set();
  for (const field of format.fields) {
    if (
      !field ||
      !Array.isArray(field.aliases) ||
      field.aliases.length === 0 ||
      !["string", "integer", "stringArray", "ignored"].includes(field.kind) ||
      (field.kind === "ignored" ? field.variable !== undefined : !variables.has(field.variable)) ||
      (field.indexTable !== undefined && !nameTables.has(field.indexTable))
    ) {
      throw new Error(`project-data character-template: invalid field ${JSON.stringify(field)}`);
    }
    for (const alias of field.aliases) {
      const key = alias.toUpperCase();
      if (!alias || aliases.has(key)) {
        throw new Error(`project-data character-template: invalid alias ${alias}`);
      }
      aliases.add(key);
    }
  }
}

function validateNameTables(format, variables) {
  if (!Array.isArray(format.tables) || format.tables.length !== 29) {
    throw new Error("project-data name-table: expected 29 canonical tables");
  }
  const stems = new Set();
  for (const table of format.tables) {
    if (
      !table ||
      !/^[A-Z][A-Z0-9]*$/.test(table.stem) ||
      (typeof table.nameVariable !== "string" && typeof table.stringVariable !== "string") ||
      !Array.isArray(table.targets) ||
      table.targets.some(
        (target) =>
          !target ||
          !/^[A-Z][A-Z0-9_]*$/.test(target.variable) ||
          !Number.isInteger(target.dimension) ||
          target.dimension < 0 ||
          target.dimension > 2,
      )
    ) {
      throw new Error(`project-data name-table: invalid table ${JSON.stringify(table)}`);
    }
    if (stems.has(table.stem)) {
      throw new Error(`project-data name-table: duplicate ${table.stem}`);
    }
    for (const variable of [
      table.nameVariable,
      table.stringVariable,
      table.priceVariable,
      ...table.targets.map((target) => target.variable),
    ].filter(Boolean)) {
      if (!variables.has(variable)) {
        throw new Error(`project-data name-table: unknown variable ${variable}`);
      }
    }
    stems.add(table.stem);
  }
  const matches = new Set(format.matches.map((value) => value.toUpperCase()));
  for (const stem of stems) {
    if (!matches.has(`${stem}.CSV`)) {
      throw new Error(`project-data name-table: ${stem}.csv missing from matches`);
    }
  }
  if (matches.size !== stems.size) {
    throw new Error("project-data name-table: matches and tables differ");
  }
}
