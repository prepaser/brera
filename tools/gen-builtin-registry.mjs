#!/usr/bin/env node

import { mkdir, readFile } from "node:fs/promises";
import { publishGeneratedFiles } from "./generator-output.mjs";
import { loadFixtures } from "./builtin-fixtures.mjs";
import { unknownSignature, commandForm } from "./builtin-signature-factories.mjs";
import { signatureOverrides } from "./builtin-signature-overrides.mjs";
import { metadataOverrides, constantEvaluationOverrides, classifyBuiltin } from "./builtin-behavior-overrides.mjs";
import { errorOverrides, descriptionOverrides, deprecationOverrides } from "./builtin-diagnostics-overrides.mjs";

const previous = JSON.parse(await readFile("spec/builtins.json", "utf8"));
const previousByName = new Map(previous.builtins.map((builtin) => [builtin.name, builtin]));
const fixtures = await loadFixtures("tests/conformance/builtins");
const names = previous.builtins.map((builtin) => builtin.name);
function signatureKind(signature, fallback) {
  const kinds = new Set(signature.forms?.map((form) => form.kind));
  if (kinds.has("command") && kinds.has("expression")) return "hybrid";
  if (kinds.has("command")) return "command";
  if (kinds.has("expression")) return "expression";
  return fallback;
}

function withMethodCommands(signature, canonical) {
  if (signature.status !== "documented") return signature;
  if (!canonical.forms.some((form) => form.kind === "command")) return signature;
  const forms = [...signature.forms];
  if (forms.some((form) => form.kind === "command" || form.kind === "hybrid")) return signature;
  for (const expression of forms.filter((form) => form.kind === "expression")) {
    const command = commandForm(expression.name, expression.parameters);
    if (expression.sameType !== undefined) command.sameType = expression.sameType;
    forms.push(command);
  }
  return { ...signature, forms };
}

const builtins = [];
for (const [id, name] of names.entries()) {
  const old = previousByName.get(name);
  const extension = old.profiles.includes("brera") ? old : undefined;
  const conformance = fixtures.get(name) ?? { normal: [], boundary: [], error: [], errors: [] };
  let builtinSignature =
    extension?.signature ??
    signatureOverrides[name] ??
    old?.signature ??
    unknownSignature();
  builtinSignature = withMethodCommands(builtinSignature, old.signature);
  const classification = classifyBuiltin(name);
  const kind = extension?.kind ?? signatureKind(builtinSignature, old.kind);
  const implementation = old?.implementation ?? "unimplemented";
  builtins.push({
    id,
    name,
    kind,
    signature: builtinSignature,
    profiles: old.profiles,
    capability: extension?.capability ?? metadataOverrides[name]?.capability ?? classification.capability,
    ...(classification.specialCapability ? { specialCapability: classification.specialCapability } : {}),
    suspension: extension?.suspension ?? metadataOverrides[name]?.suspension ?? classification.suspension,
    constantEvaluation: constantEvaluationOverrides[name] ?? old?.constantEvaluation ?? "never",
    termination:
      metadataOverrides[name]?.termination ??
      (implementation === "unsupported" ? "fault" : "returns"),
    implementation,
    ...(deprecationOverrides[name] ? { deprecated: deprecationOverrides[name] } : {}),
    errors: errorOverrides[name] ?? [...new Set([...(old?.errors ?? []), ...conformance.errors])].sort(),
    conformance: {
      normal: conformance.normal,
      boundary: conformance.boundary,
      error: conformance.error,
    },
    description:
      extension?.description ??
      descriptionOverrides[name] ??
      old?.description ??
      `erabasic builtin ${name}`,
  });
}

await mkdir("spec", { recursive: true });
await publishGeneratedFiles([{ path: "spec/builtins.json", content: `${JSON.stringify({ version: 1, builtins }, null, 2)}\n` }]);
console.log(
  `generated ${builtins.length} builtin entries ` +
    `(${builtins.filter((item) => item.signature.status === "unknown").length} unknown signatures)`,
);
