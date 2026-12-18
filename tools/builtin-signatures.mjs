import { form, unknownSignature } from "./builtin-signature-factories.mjs";

function containsName(line, name) {
  return new RegExp(`(?:^|\\s)${name}(?:\\s|\\(|$)`, "i").test(line);
}

function field(text, name) {
  return text.match(new RegExp(`\\| \\*\\*${name}\\*\\* \\|\\s*([^|]+)\\|`, "i"))?.[1]?.trim() ?? "";
}

export function signature(name, document) {
  const forms = [];
  const documentedForm = document.tableForms.find((entry) => entry.name === name);
  const syntax = document.syntax.filter((line) => containsName(line, name));
  if (documentedForm && document.expression) {
    forms.push(form(name, "expression", documentedForm.arguments, documentedForm.result, syntax));
  }
  if (document.command) {
    forms.push(form(name, "command", documentedForm?.arguments ?? document.arguments, "none", syntax));
  }
  if (!forms.length && document.expression) {
    forms.push(form(name, "expression", document.arguments, document.returns || "any", syntax));
  }
  if (document.sameType) for (const entry of forms) entry.sameType = true;
  return forms.length ? { status: "documented", forms } : unknownSignature();
}

export async function loadDocument(path, readFile, cache) {
  const cached = cache.get(path);
  if (cached) return cached;
  const text = await readFile(path, "utf8");
  const availability = field(text, "Availability").toLowerCase();
  const command = availability.includes("command");
  const expression = availability.includes("expression") || availability.includes("pseudo-variable");
  const kind = command && expression ? "hybrid" : expression ? "expression" : command ? "command" : "unknown";
  const tableForms = [...text.matchAll(/^\|\s*`?([A-Z][A-Z0-9_]*)`?\s*\|\s*([^|]*)\|\s*([^|]*)\|$/gm)]
    .map((match) => ({
      name: match[1],
      arguments: match[2].replaceAll("`", "").trim(),
      result: match[3].replaceAll("`", "").trim(),
    }));
  const syntax = [...text.matchAll(/```(?:erb)?\n([\s\S]*?)```/gi)]
    .flatMap((match) => match[1].split("\n"))
    .map((line) => line.trim())
    .filter(Boolean);
  const document = {
    kind,
    command,
    expression,
    sameType: /All arguments must be the same type\./i.test(text),
    arguments: field(text, "Arguments"),
    returns: field(text, "Returns"),
    tableForms,
    syntax,
  };
  cache.set(path, document);
  return document;
}
