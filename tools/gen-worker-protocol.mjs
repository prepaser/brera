import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { spawnSync } from "node:child_process";
import { publishGeneratedFiles } from "./generator-output.mjs";

const root = path.resolve(import.meta.dirname, "..");
const spec = JSON.parse(fs.readFileSync(path.join(root, "spec/protocol.json"), "utf8"));
const rustPath = path.join(root, "crates/brera-wasm/src/protocol_generated.rs");
const rustEventPath = path.join(root, "crates/brera-vm/src/event.rs");
const tsPath = path.join(root, "web/runtime/protocol-wire.generated.ts");
const tsEventPath = path.join(root, "web/runtime/protocol-events.generated.ts");
const check = process.argv.includes("--check");
const temporaryRoot = process.env.TMPDIR ?? path.join(root, "build", ".tmp");

const pascal = (value) => value[0].toUpperCase() + value.slice(1);
const snake = (value) => value.replace(/[A-Z]/g, (match) => `_${match.toLowerCase()}`);
const screaming = (value) =>
  value.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toUpperCase();

function formatRust(source, label) {
  fs.mkdirSync(temporaryRoot, { recursive: true, mode: 0o700 });
  const directory = fs.mkdtempSync(path.join(temporaryRoot, "brera-protocol-"));
  const file = path.join(directory, "generated.rs");
  try {
    fs.writeFileSync(file, source);
    const result = spawnSync("rustfmt", ["--edition", "2024", file], {
      encoding: "utf8",
    });
    if (result.status !== 0) {
      throw new Error(result.stderr || `rustfmt failed for ${label}`);
    }
    return fs.readFileSync(file, "utf8");
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
}

function rustType(type) {
  if (type.startsWith("optional:") || type.startsWith("nullable:")) {
    return `Option<${rustType(type.slice(type.indexOf(":") + 1))}>`;
  }
  if (type.startsWith("array:")) return `Vec<${rustType(type.slice(6))}>`;
  if (type.startsWith("box:")) return `Box<${rustType(type.slice(4))}>`;
  if (type.startsWith("arc:")) return `std::sync::Arc<${rustType(type.slice(4))}>`;
  if (type.startsWith("tuple:")) {
    return `(${type.slice(6).split(",").map(rustType).join(", ")})`;
  }
  return {
    string: "String",
    eraString: "brera_core::EraString",
    bool: "bool",
    i32: "i32",
    i64: "i64",
    u32: "u32",
    u64: "u64",
    bytes: "ByteBuf",
    byteVec: "Vec<u8>",
    Alignment: "String",
    RuntimeValue: "Value",
    SaveDocument: "SaveDocument",
    EsavDocument: "esav::Document",
    RsavDocument: "rsav::Document",
  }[type] ?? type;
}

function tsType(type) {
  if (type.startsWith("optional:") || type.startsWith("nullable:")) {
    return `${tsType(type.slice(type.indexOf(":") + 1))} | null`;
  }
  if (type.startsWith("array:")) return `Array<${tsType(type.slice(6))}>`;
  if (type.startsWith("box:") || type.startsWith("arc:")) return tsType(type.slice(4));
  if (type.startsWith("tuple:")) {
    return `[${type.slice(6).split(",").map(tsType).join(", ")}]`;
  }
  return {
    string: "string",
    eraString: "string",
    bool: "boolean",
    i32: "number",
    i64: "bigint | number",
    u32: "number",
    u64: "bigint | number",
    bytes: "Uint8Array",
    byteVec: "Uint8Array",
    Alignment: '"LEFT" | "CENTER" | "RIGHT"',
    Span: "{ source: number; line: number; column: number; length: number }",
    ProgramBundle: 'Omit<ProgramBundle, "dataFiles">',
  }[type] ?? type;
}

function rustVariant(name, fields, request = false) {
  const values = Object.entries(fields);
  if (!values.length) return `    ${pascal(name)},`;
  const body = values
    .map(([field, type]) => {
      const borrowed = request && (name === "loadArtifact" || name === "reloadArtifact") && field === "artifact";
      const attribute =
        borrowed
          ? '        #[serde(borrow, with = "serde_bytes")]\n'
          : field === "dataFiles"
          ? "        #[serde(default)]\n"
          : type.startsWith("optional:")
            ? '        #[serde(default, skip_serializing_if = "Option::is_none")]\n'
          : type === "byteVec"
            ? '        #[serde(with = "serde_bytes")]\n'
            : "";
      return `${attribute}        ${snake(field)}: ${borrowed ? "std::borrow::Cow<'a, [u8]>" : rustType(type)},`;
    })
    .join("\n");
  return `    ${pascal(name)} {\n${body}\n    },`;
}

function runtimeFaultRustType(name, type) {
  if (name === "message") return "Box<str>";
  if (name === "function" || name === "variable") return "Option<Box<str>>";
  if (name === "frames") return "Box<[(String, Span)]>";
  if (name === "indices") return "Box<[i64]>";
  return rustType(type);
}

function tsVariant(name, fields) {
  const values = Object.entries(fields);
  if (!values.length) return `  | { type: "${name}" }`;
  const body = values
    .map(([field, type]) => {
      const optional = type.startsWith("optional:");
      const effective = optional ? type.slice(9) : type;
      return `      ${field}${optional ? "?" : ""}: ${tsType(effective)};`;
    })
    .join("\n");
  return `  | {\n      type: "${name}";\n${body}\n    }`;
}

const rustSource = `// Generated by tools/gen-worker-protocol.mjs. Do not edit.
use brera_codec::{esav, rsav};
use brera_core::{CompileSourceDescriptor, ProgramBundle, Span};
use brera_vm::{DebugBreakpoint, DebugBreakpointResolution, DebugCommand, HostRequest, HostResponse, RuntimeFault, SaveDocument, Value, VmEvent};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;

pub(crate) const PROTOCOL_VERSION: u32 = ${spec.version};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Request<'a> {
${Object.entries(spec.requests).map(([name, fields]) => rustVariant(name, fields, true)).join("\n")}
}

#[derive(Deserialize)]
pub(crate) struct ProjectDataFile {
${Object.entries(spec.projectDataFile).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompileDiagnostic {
${Object.entries(spec.compileDiagnostic).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompileStats {
${Object.entries(spec.compileStats).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConsoleDisplay {
${Object.entries(spec.consoleDisplay).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkippedFunctionDiagnostic {
${Object.entries(spec.skippedFunctionDiagnostic).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReloadIssue {
${Object.entries(spec.reloadIssue).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApproximationEvent {
${Object.entries(spec.approximationEvent).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecutionSummary {
${Object.entries(spec.executionSummary).map(([name, type]) => `    pub(crate) ${snake(name)}: ${rustType(type)},`).join("\n")}
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CodecFormat {
${spec.codecFormats.map((name) => `    ${pascal(name)},`).join("\n")}
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "format", content = "document", rename_all = "camelCase")]
pub(crate) enum CodecDocument {
${Object.entries(spec.codecDocuments).map(([name, type]) => `    ${pascal(name)}(${rustType(type)}),`).join("\n")}
}

#[derive(Deserialize)]
pub(crate) struct RequestPacket<'a> {
    pub(crate) protocol: u32,
    #[serde(borrow)]
    pub(crate) request: Request<'a>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Response {
${Object.entries(spec.responses).map(([name, fields]) => rustVariant(name, fields)).join("\n")}
}
`;
const rust = formatRust(rustSource, "worker protocol");

const imports = [
  "CompileSourceDescriptor",
  "DebugBreakpoint",
  "DebugBreakpointResolution",
  "DebugCommand",
  "EsavDocument",
  "HostRequest",
  "HostResponse",
  "ProgramBundle",
  "RsavDocument",
  "SaveDocument",
  "RuntimeValue",
  "RuntimeFault",
  "VmEvent",
];
const ts = `// Generated by tools/gen-worker-protocol.mjs. Do not edit.
import type { ${imports.join(", ")} } from "./protocol.js";

export const PROTOCOL_VERSION = ${spec.version} as const;
export const CODEC_FORMAT_VALUES = ${JSON.stringify(spec.codecFormats)} as const;

export const RUNTIME_REQUEST_SCHEMAS = ${JSON.stringify(spec.requests, null, 2)} as const satisfies Record<string, Record<string, string>>;
export const RUNTIME_RESPONSE_SCHEMAS = ${JSON.stringify(spec.responses, null, 2)} as const satisfies Record<string, Record<string, string>>;

export interface ProjectDataFile {
${Object.entries(spec.projectDataFile).map(([name, type]) => {
  const optional = type.startsWith("optional:");
  const effective = optional ? type.slice(9) : type;
  return `  ${name}${optional ? "?" : ""}: ${tsType(effective)};`;
}).join("\n")}
}

export interface CompileDiagnostic {
${Object.entries(spec.compileDiagnostic).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface CompileStats {
${Object.entries(spec.compileStats).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface ConsoleDisplay {
${Object.entries(spec.consoleDisplay).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface SkippedFunctionDiagnostic {
${Object.entries(spec.skippedFunctionDiagnostic).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface ReloadIssue {
${Object.entries(spec.reloadIssue).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface ApproximationEvent {
${Object.entries(spec.approximationEvent).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export interface ExecutionSummary {
${Object.entries(spec.executionSummary).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export type CodecFormat = ${spec.codecFormats.map((name) => `"${name}"`).join(" | ")};

export type CodecDocument =
${Object.entries(spec.codecDocuments).map(([name, type]) => `  | { format: "${name}"; document: ${tsType(type)} }`).join("\n")};

export type RuntimeRequest =
${Object.entries(spec.requests).map(([name, fields]) => tsVariant(name, fields)).join("\n")};

export type RuntimeResponse =
${Object.entries(spec.responses).map(([name, fields]) => tsVariant(name, fields)).join("\n")};
`;

const rustEventsSource = `// Generated by tools/gen-worker-protocol.mjs. Do not edit.
use brera_core::{AudioCommand, GraphicsCommand, Span, TextBoxCommand};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;

use crate::{SaveDocument, Value};

${Object.entries(spec.stringEnums)
  .filter(([name]) =>
    name === "InputKind" || name === "HtmlLayoutOperation" || name === "DebugPauseReason",
  )
  .map(
    ([name, values]) => `#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ${name} {
${values.map((value) => `    ${pascal(value)},`).join("\n")}
}`,
  )
  .join("\n\n")}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum OutputOp {
${Object.entries(spec.outputOps).map(([name, fields]) => rustVariant(name, fields)).join("\n")}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostRequest {
${Object.entries(spec.hostRequests).map(([name, fields]) => rustVariant(name, fields)).join("\n")}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostResponse {
${Object.entries(spec.hostResponses).map(([name, fields]) => rustVariant(name, fields)).join("\n")}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeFault {
${Object.entries(spec.runtimeFault).map(([name, type]) => `    pub ${snake(name)}: ${runtimeFaultRustType(name, type)},`).join("\n")}
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VmEvent {
${Object.entries(spec.vmEvents).map(([name, fields]) => rustVariant(name, fields)).join("\n")}
}
`;
const rustEvents = formatRust(rustEventsSource, "VM events");

const tsEvents = `// Generated by tools/gen-worker-protocol.mjs. Do not edit.
import type { RuntimeValue, SaveDocument } from "./protocol.js";

${Object.entries(spec.stringEnums)
  .map(
    ([name, values]) =>
      `export const ${screaming(name)}_VALUES = ${JSON.stringify(values)} as const;\nexport type ${name} = (typeof ${screaming(name)}_VALUES)[number];`,
  )
  .join("\n")}

export const HOST_REQUEST_SCHEMAS = ${JSON.stringify(spec.hostRequests, null, 2)} as const satisfies Record<string, Record<string, string>>;
export const HOST_RESPONSE_SCHEMAS = ${JSON.stringify(spec.hostResponses, null, 2)} as const satisfies Record<string, Record<string, string>>;

export type OutputOp =
${Object.entries(spec.outputOps).map(([name, fields]) => tsDiscriminatedVariant("op", name, fields)).join("\n")};

export type HostRequest =
${Object.entries(spec.hostRequests).map(([name, fields]) => tsDiscriminatedVariant("kind", name, fields)).join("\n")};

export type HostResponse =
${Object.entries(spec.hostResponses).map(([name, fields]) => tsVariant(name, fields)).join("\n")};

export interface RuntimeFault {
${Object.entries(spec.runtimeFault).map(([name, type]) => `  ${name}: ${tsType(type)};`).join("\n")}
}

export type VmEvent =
${Object.entries(spec.vmEvents).map(([name, fields]) => tsVariant(name, fields)).join("\n")};
`;

function tsDiscriminatedVariant(tag, name, fields) {
  const values = Object.entries(fields);
  if (!values.length) return `  | { ${tag}: "${name}" }`;
  const body = values
    .map(([field, type]) => {
      const optional = type.startsWith("optional:");
      const effective = optional ? type.slice(9) : type;
      return `      ${field}${optional ? "?" : ""}: ${tsType(effective)};`;
    })
    .join("\n");
  return `  | {\n      ${tag}: "${name}";\n${body}\n    }`;
}

const generated = [
  [rustPath, rust],
  [tsPath, ts],
  [rustEventPath, rustEvents],
  [tsEventPath, tsEvents],
];
if (check) {
  for (const [file, content] of generated) {
    if (!fs.existsSync(file) || fs.readFileSync(file, "utf8") !== content) {
      throw new Error(`${path.relative(root, file)} is stale; run npm run gen:protocol`);
    }
  }
} else {
  await publishGeneratedFiles(generated.map(([path, content]) => ({ path, content })));
}
console.log(`${check ? "validated" : "generated"} worker protocol v${spec.version}`);
