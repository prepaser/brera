#!/usr/bin/env node

import { readFile } from "node:fs/promises";

const registry = JSON.parse(await readFile("spec/builtins.json", "utf8"));
const failures = [];
const names = new Set();
const registryNames = new Set(registry.builtins.map((builtin) => builtin.name));
const specialCapabilities = new Set(["map", "gfx", "html", "font", "sprite", "audio"]);

if (registry.version !== 1 || !Array.isArray(registry.builtins)) {
  fail("spec/builtins.json must contain a builtins array");
} else {
  for (const [index, builtin] of registry.builtins.entries()) {
    if (builtin.id !== index) fail(`${builtin.name}: id ${builtin.id} is not dense at ${index}`);
    if (names.has(builtin.name)) fail(`${builtin.name}: duplicate name`);
    names.add(builtin.name);
    if (!["supported", "partial", "unimplemented", "unsupported"].includes(builtin.implementation)) {
      fail(`${builtin.name}: invalid implementation status`);
    }
    if (!["returns", "fault"].includes(builtin.termination)) {
      fail(`${builtin.name}: invalid termination mode`);
    }
    if (!["never", "arguments", "context"].includes(builtin.constantEvaluation)) {
      fail(`${builtin.name}: invalid constant evaluation mode`);
    }
    if (builtin.specialCapability !== undefined && !specialCapabilities.has(builtin.specialCapability)) {
      fail(`${builtin.name}: invalid special capability ${builtin.specialCapability}`);
    }
    const expectedSpecialCapability = specialCapabilityFor(builtin.name);
    if (builtin.specialCapability !== expectedSpecialCapability) {
      fail(`${builtin.name}: special capability does not match its semantic family`);
    }
    validateSignature(builtin);
    if (
      builtin.deprecated != null &&
      (typeof builtin.deprecated !== "object" ||
        typeof builtin.deprecated.replacement !== "string" ||
        !builtin.deprecated.replacement)
    ) {
      fail(`${builtin.name}: invalid deprecation metadata`);
    }
    for (const kind of ["normal", "boundary", "error"]) {
      if (["supported", "partial"].includes(builtin.implementation)) {
        if (!builtin.conformance[kind]?.length) {
          fail(
            `${builtin.name}: ${builtin.implementation} builtin lacks a ${kind} fixture`,
          );
        }
      }
      for (const path of builtin.conformance[kind] ?? []) {
        await validateConformanceFixture(builtin, kind, path);
      }
    }
    if (builtin.implementation === "unsupported") {
      if (builtin.termination !== "fault") {
        fail(`${builtin.name}: unsupported callable must terminate with a fault`);
      }
      if (!builtin.errors.includes("E_BUILTIN_UNSUPPORTED")) {
        fail(`${builtin.name}: unsupported callable lacks E_BUILTIN_UNSUPPORTED`);
      }
      if (!builtin.conformance.error?.length) {
        fail(`${builtin.name}: unsupported callable lacks an explicit fault fixture`);
      }
    }
  }
  for (const builtin of registry.builtins) {
    const replacement = builtin.deprecated?.replacement;
    if (replacement && (!names.has(replacement) || replacement === builtin.name)) {
      fail(`${builtin.name}: invalid deprecation replacement ${replacement}`);
    }
  }
}

function specialCapabilityFor(name) {
  if (/^(?:HTML_PRINT|HTML_PRINT_ISLAND|HTML_PRINT_ISLAND_CLEAR|HTML_STRINGLEN|HTML_STRINGLINES|HTML_SUBSTRING)$/.test(name)) return "html";
  if (/^(?:CHKFONT|FONT|GETFONT|SETFONT|G(?:GET|SET)FONT)/.test(name)) return "font";
  if (/^(?:SPRITE|CBG.*SPRITE|GDRAWSPRITE)/.test(name)) return "sprite";
  if (/^(?:PLAYBGM|PLAYSOUND|STOPBGM|STOPSOUND|SETBGM|SETSOUND|EXISTSOUND)/.test(name)) return "audio";
  if (/^(?:G(?:CLEAR|CREATE|DASHSTYLE|DISPOSE|DRAW|FILL|GET|HEIGHT|LOAD|ROTATE|SAVE|SET|WIDTH)|CBG|PRINT_IMG|(?:SET|CLEAR|REMOVE)BGIMAGE|BITMAP_)/.test(name)) {
    return "gfx";
  }
  return undefined;
}

if (failures.length) {
  console.error(failures.map((failure) => `- ${failure}`).join("\n"));
  process.exitCode = 1;
} else {
  const counts = registry.builtins.reduce((groups, builtin) => {
    groups[builtin.implementation] = (groups[builtin.implementation] ?? 0) + 1;
    return groups;
  }, {});
  console.log(
    `validated ${registry.builtins.length} builtins: ` +
      Object.entries(counts)
        .map(([level, count]) => `${level}=${count}`)
        .join(", "),
  );
}

function validateSignature(builtin) {
  if (!["documented", "unknown"].includes(builtin.signature?.status)) {
    fail(`${builtin.name}: invalid signature status`);
    return;
  }
  for (const form of builtin.signature.forms ?? []) {
    if (form.sameType !== undefined && typeof form.sameType !== "boolean") {
      fail(`${builtin.name}: sameType must be boolean`);
    }
    if (form.arity.min < 0 || (form.arity.max !== null && form.arity.max < form.arity.min)) {
      fail(`${builtin.name}: invalid arity`);
    }
    const variadic = form.parameters.filter((parameter) => parameter.variadic);
    if (variadic.length > 1 || (variadic.length && !form.parameters.at(-1)?.variadic)) {
      fail(`${builtin.name}: variadic parameter must be unique and last`);
    }
  }
}

async function validateConformanceFixture(builtin, kind, path) {
  const { name } = builtin;
  if (typeof path !== "string" || !path.startsWith("tests/conformance/builtins/")) {
    fail(`${name}: invalid ${kind} fixture path`);
    return;
  }
  let fixture;
  try {
    fixture = JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    fail(`${name}: cannot read ${path}: ${error.message}`);
    return;
  }
  const subjects =
    typeof fixture.builtin === "string"
      ? [fixture.builtin]
      : Array.isArray(fixture.builtins)
        ? fixture.builtins
        : [];
  const related = fixture.relatedBuiltins ?? [];
  if (
    !Array.isArray(related) ||
    related.some(
      (relatedName) =>
        typeof relatedName !== "string" ||
        !registryNames.has(relatedName) ||
        subjects.includes(relatedName),
    )
  ) {
    fail(`${name}: ${path} has invalid related builtin metadata`);
  }
  const validSource =
    typeof fixture.source === "string" ||
    (Array.isArray(fixture.sources) &&
      fixture.sources.length > 0 &&
      fixture.sources.every(
        (source) =>
          typeof source?.path === "string" &&
          typeof source?.text === "string" &&
          Number.isInteger(source?.layer),
      ));
  if (!subjects.includes(name) || fixture.kind !== kind || !validSource) {
    fail(`${name}: ${path} has invalid identity or source`);
  }
  const outcomes = ["output", "fault", "diagnostic"].filter(
    (field) => typeof fixture[field] === "string",
  );
  if (outcomes.length !== 1) fail(`${name}: ${path} must declare one expected outcome`);
  if (fixture.preFaultOutput !== undefined && (typeof fixture.preFaultOutput !== "string" || typeof fixture.fault !== "string")) {
    fail(`${name}: ${path} preFaultOutput requires a fault and string output`);
  }
  for (const field of ["diagnosticFunction", "diagnosticStatement"]) {
    if (fixture[field] !== undefined && (typeof fixture[field] !== "string" || !fixture[field] || typeof fixture.diagnostic !== "string")) {
      fail(`${name}: ${path} ${field} requires a diagnostic and nonempty string`);
    }
  }
  if (kind === "error" && outcomes[0] === "output") {
    fail(`${name}: ${path} error fixture must fault or diagnose`);
  }
  if (
    kind !== "error" &&
    outcomes[0] !== "output" &&
    !(builtin.termination === "fault" && outcomes[0] === "fault")
  ) {
    fail(`${name}: ${path} ${kind} fixture must produce output`);
  }
  if (
    kind === "error" &&
    outcomes[0] !== undefined &&
    !builtin.errors.includes(fixture[outcomes[0]])
  ) {
    fail(`${name}: ${path} outcome is absent from declared errors`);
  }
}

function fail(message) {
  failures.push(message);
}
