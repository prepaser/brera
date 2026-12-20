import { MAX_PROJECT_DIRECTORIES } from "./project-scan-policy.js";
import { hasSkippedResourceSegment, type FileProvider, type ProviderEntry } from "./provider.js";
import { mapProviderTasks } from "./provider-revision.js";

const entryName = (entry: ProviderEntry) => entry.path.slice(entry.path.lastIndexOf("/") + 1).toLowerCase();

export async function findGames(provider: Pick<FileProvider, "list">, signal: AbortSignal): Promise<string[]> {
  const games: string[] = [];
  let directories = [""];
  let scanned = 0;
  for (let depth = 0; depth <= 2 && directories.length; depth++) {
    const children = await mapProviderTasks(directories, 8, signal, async (path, scanSignal) => {
      const entries = await provider.list(path, scanSignal);
      const folders: string[] = [];
      let erb = "";
      let csv = "";
      let game = false;
      for (const entry of entries) {
        if (entry.invalidUtf8 || entry.literalBackslash) continue;
        const name = entryName(entry);
        if (!entry.directory) {
          if (path && name === "extension.json") return [];
          if (name === "emuera.config" || name.endsWith(".erb") || (!path && name.endsWith(".erh"))) game = true;
        } else if (name === "erb") erb = entry.path;
        else if (name === "csv") csv = entry.path;
        else if (depth < 2 && !name.startsWith(".") && name !== "extensions" && !hasSkippedResourceSegment(name)) {
          folders.push(entry.path);
        }
      }
      if (!path && (game || erb || csv)) {
        games.push("");
        return [];
      }
      if (game || (erb && csv) ||
          (erb && await containsSources(provider, erb, ".erb", scanSignal)) ||
          (csv && await containsSources(provider, csv, ".csv", scanSignal))) {
        games.push(path);
        return [];
      }
      scanned += folders.length;
      if (scanned > MAX_PROJECT_DIRECTORIES) {
        throw new Error("Too many folders to search. Choose a smaller library or a game folder.");
      }
      return folders;
    });
    directories = children.flat();
  }
  return games.sort((left, right) => left.localeCompare(right));
}

async function containsSources(provider: Pick<FileProvider, "list">, path: string, suffix: string, signal?: AbortSignal): Promise<boolean> {
  const entries = await provider.list(path, signal);
  const matches = (entry: ProviderEntry) => !entry.directory && entryName(entry).endsWith(suffix);
  if (entries.some(matches)) return true;
  if (suffix === ".erb") {
    for (const entry of entries) {
      if (entry.directory && !entry.invalidUtf8 && !entry.literalBackslash &&
          (await provider.list(entry.path, signal)).some(matches)) return true;
    }
  }
  return false;
}
