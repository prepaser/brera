#!/usr/bin/env node

import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";

async function readRustTree(root) {
  const entries = await readdir(root, { withFileTypes: true });
  const sources = await Promise.all(
    entries.map((entry) => {
      const path = join(root, entry.name);
      if (entry.isDirectory()) return readRustTree(path);
      return entry.name.endsWith(".rs") ? readFile(path, "utf8") : "";
    }),
  );
  return sources.join("\n");
}

const registry = JSON.parse(await readFile("spec/builtins.json", "utf8"));
const pureBuiltins = await readFile(
  "crates/brera-core/src/pure_builtin.rs",
  "utf8",
);
const compiler = await readRustTree("crates/brera-core/src/compiler");
const printLowering = await readFile("crates/brera-core/src/commands/print.rs", "utf8");
const hirLowering = await readFile("crates/brera-core/src/hir.rs", "utf8");
const graphicsLowering = await readFile(
  "crates/brera-core/src/commands/graphics.rs",
  "utf8",
);
const inputLowering = await readFile("crates/brera-core/src/commands/input.rs", "utf8");
const characterLowering = await readFile(
  "crates/brera-core/src/commands/character.rs",
  "utf8",
);
const variableLowering = await readFile(
  "crates/brera-core/src/commands/variable_command.rs",
  "utf8",
);
const saveLowering = await readFile("crates/brera-core/src/commands/save.rs", "utf8");
const mediaLowering = await readFile("crates/brera-core/src/commands/media.rs", "utf8");
const arrayLowering = await readFile(
  "crates/brera-core/src/commands/array_command.rs",
  "utf8",
);
const assignmentLowering = await readFile(
  "crates/brera-core/src/commands/assignment_command.rs",
  "utf8",
);
const trainingLowering = await readFile("crates/brera-core/src/commands/training.rs", "utf8");
const outputLowering = await readFile(
  "crates/brera-core/src/commands/output_command.rs",
  "utf8",
);
const consoleStyleLowering = await readFile(
  "crates/brera-core/src/commands/console_style.rs",
  "utf8",
);
const consoleControlLowering = await readFile(
  "crates/brera-core/src/commands/console_control.rs",
  "utf8",
);
const runtimeControlLowering = await readFile(
  "crates/brera-core/src/commands/runtime_control.rs",
  "utf8",
);
const randomLowering = await readFile(
  "crates/brera-core/src/commands/random_command.rs",
  "utf8",
);
const referenceLowering = await readFile(
  "crates/brera-core/src/commands/reference_command.rs",
  "utf8",
);
const statusOutputLowering = await readFile(
  "crates/brera-core/src/commands/status_output.rs",
  "utf8",
);
const hostCommandLowering = await readFile(
  "crates/brera-core/src/commands/host_command.rs",
  "utf8",
);
const controlLowering = await readFile("crates/brera-core/src/commands/control.rs", "utf8");
const csvLowering = await readFile("crates/brera-core/src/commands/csv_command.rs", "utf8");
const dataBlockLowering = await readFile("crates/brera-core/src/commands/data_block.rs", "utf8");
const dataTableLowering = await readFile(
  "crates/brera-core/src/commands/data_table_command.rs",
  "utf8",
);
const flowLowering = await readFile("crates/brera-core/src/commands/flow.rs", "utf8");
const textLowering = await readFile("crates/brera-core/src/commands/text_command.rs", "utf8");
const commandLowering = `${compiler}\n${hirLowering}\n${printLowering}\n${graphicsLowering}\n${inputLowering}\n${characterLowering}\n${variableLowering}\n${saveLowering}\n${mediaLowering}\n${arrayLowering}\n${assignmentLowering}\n${trainingLowering}\n${outputLowering}\n${consoleStyleLowering}\n${consoleControlLowering}\n${runtimeControlLowering}\n${randomLowering}\n${referenceLowering}\n${statusOutputLowering}\n${hostCommandLowering}\n${controlLowering}\n${csvLowering}\n${dataBlockLowering}\n${dataTableLowering}\n${flowLowering}\n${textLowering}`;
const failures = [];
const compilerCalls = (name) =>
  new RegExp(`\\b${name}\\(&?command\\)`).test(compiler);

for (const builtin of registry.builtins) {
  if (
    builtin.constantEvaluation === "arguments" &&
    !pureBuiltins.includes(`builtin_id::${builtin.name}`)
  ) {
    failures.push(
      `${builtin.name}: argument-constant builtin lacks shared evaluator dispatch`,
    );
  }
  if (builtin.implementation !== "supported") continue;
  const forms = builtin.signature.forms ?? [];
  const hasExpression = forms.some(
    (form) => form.kind === "expression" || form.kind === "hybrid",
  );
  const hasCommand = forms.some(
    (form) => form.kind === "command" || form.kind === "hybrid",
  );
  const methodCommandDispatched =
    hasExpression &&
    hirLowering.includes("fn method_command_return") &&
    hirLowering.includes("MethodReturn(ValueType)") &&
    hirLowering.includes("builtin.and_then(method_command_return)") &&
    compiler.includes("HirCommand::MethodReturn(return_type)");
  const printFamilyDispatched =
    (/^PRINT(?:FORMS|FORM|S|V)?(?:K|D)?(?:L|W|N)?$/.test(builtin.name) ||
      /^PRINTSINGLE(?:FORMS|FORM|S|V)?(?:K|D)?$/.test(builtin.name)) &&
    printLowering.includes("fn standard(command: &str)") &&
    compiler.includes("HirPrint::Standard");
  const columnPrintFamilyDispatched =
    /^PRINT(?:FORM)?(?:C|LC)(?:K|D)?$/.test(builtin.name) &&
    printLowering.includes("fn standard(command: &str)") &&
    compiler.includes("column: spec.column");
  const printDataFamilyDispatched =
    /^PRINTDATA(?:(?:K|D)?(?:L|W)?)$/.test(builtin.name) &&
    !/[KD].*[KD]/.test(builtin.name.slice("PRINTDATA".length)) &&
    printLowering.includes("fn data(command: &str)") &&
    compiler.includes("HirPrint::Data");
  if (
    hasCommand &&
    !commandLowering.includes(`"${builtin.name}"`) &&
    !methodCommandDispatched &&
    !printFamilyDispatched &&
    !columnPrintFamilyDispatched &&
    !printDataFamilyDispatched
  ) {
    failures.push(`${builtin.name}: supported command lacks compiler lowering`);
  }
}

if (failures.length) {
  console.error(failures.map((failure) => `- ${failure}`).join("\n"));
  process.exitCode = 1;
} else {
  console.log("validated builtin lowering structure");
}
