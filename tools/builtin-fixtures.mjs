import { readdir, readFile } from "node:fs/promises";

export async function loadFixtures(root) {
  const index = new Map();
  for (const file of (await readdir(root)).filter((entry) => entry.endsWith(".json")).sort()) {
    const path = `${root}/${file}`;
    const fixture = JSON.parse(await readFile(path, "utf8"));
    const builtins = typeof fixture.builtin === "string"
      ? [fixture.builtin]
      : Array.isArray(fixture.builtins)
        && fixture.builtins.length > 0
        && fixture.builtins.every((name) => typeof name === "string")
        ? fixture.builtins
        : null;
    if (!builtins || !["normal", "boundary", "error"].includes(fixture.kind)) {
      throw new Error(`${path}: invalid builtin fixture identity`);
    }
    for (const builtin of builtins) {
      const entry = index.get(builtin) ?? { normal: [], boundary: [], error: [], errors: [] };
      entry[fixture.kind].push(path);
      const code = fixture.fault ?? fixture.diagnostic;
      if (typeof code === "string") entry.errors.push(code);
      index.set(builtin, entry);
    }
  }
  return index;
}
