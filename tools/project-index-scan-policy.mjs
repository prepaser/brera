import { fileURLToPath } from "node:url";
import { build } from "esbuild";

export async function loadProjectIndexScanPolicy() {
  const { outputFiles: [policy] } = await build({
    stdin: {
      contents: `export * from ${JSON.stringify(fileURLToPath(new URL("../web/runtime/project-scan-policy.ts", import.meta.url)))}; export { isProjectFile, isRuntimeConfigFile } from ${JSON.stringify(fileURLToPath(new URL("../web/runtime/provider-project.ts", import.meta.url)))};`,
      resolveDir: fileURLToPath(new URL("..", import.meta.url)),
      loader: "ts",
    },
    bundle: true,
    format: "esm",
    platform: "node",
    write: false,
  });
  return await import(`data:text/javascript;base64,${Buffer.from(policy.contents).toString("base64")}`);
}
