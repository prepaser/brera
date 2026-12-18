import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const directory = await mkdtemp(join(tmpdir(), "brera-diagnostics-test-"));
try {
  const output = join(directory, "diagnostics.mjs");
  await build({ entryPoints: ["web/runtime/diagnostics.ts"], outfile: output, bundle: true, format: "esm", platform: "node", target: "es2023" });
  const { createRedactedDiagnostics } = await import(pathToFileURL(output));
  const secret = "PRIVATE_TEST_VALUE";
  const diagnostics = await createRedactedDiagnostics(
    {
      variables: new Map([["SECRET", { type: "string", value: secret }]]),
      frames: [{ function: secret, span: { source: 0, line: 7, column: 2, length: 3 } }],
      sources: [`/home/user/${secret}.ERB`],
      approximations: [{ builtin: "CHKFONT", reason: "browser-font-metrics", span: { source: 0, line: 7, column: 2, length: 3 }, count: 2 }],
      compileStats: null,
      skippedFunctions: [{ name: secret, span: { source: 0, line: 1, column: 1, length: 1 }, diagnostics: [] }],
      execution: { functions: [secret], builtins: ["CHKFONT"], specialCapabilities: ["font"] },
    },
    {
      version: 1,
      columns: 80,
      nextId: 2,
      history: [{ id: 1, text: secret, segments: [{ text: secret }], alignment: "LEFT", noBreak: false, single: false, transient: false }],
      open: [{ text: secret }],
      redraw: true,
      style: 0,
      noBreak: false,
      alignment: "LEFT",
      pendingChoices: [{ text: secret, input: { type: "int", value: 1n } }],
      activeChoiceGeneration: "4",
      choicesClickable: true,
      temporaryLineId: null,
      island: null,
    },
    {
      build: "test",
      protocol: 66,
      projectFingerprint: "fingerprint",
      runtimeState: "paused",
      input: null,
      recentReplay: { enabled: true, steps: 3, bytes: 128 },
    },
  );
  const serialized = JSON.stringify(diagnostics);
  assert.doesNotMatch(serialized, new RegExp(secret));
  assert.doesNotMatch(serialized, /\/home\/user/u);
  assert.match(serialized, /CHKFONT/);
  assert.match(serialized, /browser-font-metrics/);
  assert.equal(diagnostics.execution.functionCount, 1);
  console.log("diagnostics redaction ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
