import { bundleSources } from "./editor-source-helpers.js";
import { createEditorSourceReader } from "./editor-source-reader.js";
import type { EditorSourceTarget, EditorSourceWorkspace } from "./editor-source-types.js";
import {
  applyExtensionsSources,
  extensionRuntimeLayerMap,
  selectHotkey,
  type LoadedExtension,
  type LoadedExtensionSelection,
} from "./extension.js";
import type { ExtensionReport } from "./extension-report.js";
import { encodePacket, type ProgramBundle, type ProgramSource } from "./protocol.js";
import { OverlayFileProvider, persistentProviderIdentity, type FileProvider } from "./provider.js";
import { digest, projectFingerprint } from "./replay.js";
import { sourceTarget } from "./source-persistence.js";

export function extensionProvider(provider: FileProvider, selection: LoadedExtensionSelection | null): FileProvider {
  const extensions = selection?.extensions ?? [];
  const lower = extensions.filter((selected) => selected.manifest.priority < 0).toReversed();
  const upper = extensions.filter((selected) => selected.manifest.priority >= 0);
  return [
    ...lower.map((selected) => ({ selected, baseFirst: true })),
    ...upper.map((selected) => ({ selected, baseFirst: false })),
  ].reduce<FileProvider>(
    (base, { selected, baseFirst }) =>
      new OverlayFileProvider(base, selected.provider, selected.manifest.id, baseFirst),
    provider,
  );
}

export async function extensionQuickScope(
  selection: LoadedExtensionSelection | null,
): Promise<string> {
  if (!selection) return "";
  const activeSources = selection.sources.filter(source => source.extensions.length);
  const packageScope = ({ manifest, packagePath }: LoadedExtension) => ({
    id: manifest.id,
    priority: manifest.priority,
    ...(manifest.version ? { version: manifest.version } : {}),
    packagePath,
  });
  if (activeSources.length === 1) {
    return digest(encodePacket({
      root: await persistentProviderIdentity(activeSources[0]!.root.identity),
      extensions: selection.extensions.map(packageScope),
    }));
  }
  const roots = await Promise.all(activeSources.map(async source => ({
    source,
    identity: await persistentProviderIdentity(source.root.identity),
  })));
  return digest(encodePacket({
    extensions: selection.extensions.map(extension => ({
      root: roots.find(({ source }) => source.extensions.includes(extension))!.identity,
      ...packageScope(extension),
    })),
  }));
}

export async function quickContinuationScope(
  bundle: ProgramBundle,
  selection: LoadedExtensionSelection | null,
): Promise<string> {
  return projectFingerprint({
    profile: bundle.profile,
    sources: bundle.sources.map(({ path, layer }) => ({ path, layer })),
    dataFiles: (bundle.dataFiles ?? []).map(({ path, layer }) => ({ path, layer: layer ?? 0 })),
    ...(bundle.hotkeySource
      ? { hotkeySource: { path: bundle.hotkeySource.path, layer: bundle.hotkeySource.layer } }
      : {}),
    extensions: (selection?.extensions ?? []).map(({ manifest, packagePath }) => ({
      id: manifest.id,
      priority: manifest.priority,
      ...(manifest.version ? { version: manifest.version } : {}),
      packagePath,
    })),
  });
}

export async function sourceWorkspace(
  projectProvider: FileProvider,
  project: ProgramBundle,
  selection: LoadedExtensionSelection | null,
  debugMode: boolean,
  signal?: AbortSignal,
): Promise<{ workspace: EditorSourceWorkspace; bundle: ProgramBundle; report: ExtensionReport }> {
  const extensions = selection?.extensions ?? [];
  const ranks = extensionRuntimeLayerMap(project, extensions);
  const projectSources = project.sources.map(cloneProgramSource);
  const extensionSources = extensions.map((extension) =>
    extension.rawSources.map(cloneProgramSource));
  const projectHotkey = project.hotkeySource ? cloneProgramSource(project.hotkeySource) : null;
  const extensionHotkeys = extensions.map((extension) =>
    extension.rawHotkeySource ? cloneProgramSource(extension.rawHotkeySource) : null);
  const extensionSourceCount = extensionSources.reduce(
    (total, sources) => total + sources.length,
    0,
  );
  const projectHotkeyIndex = projectSources.length + extensionSourceCount;
  const projectSourceCount = projectSources.length;
  const extensionSourceCounts = extensionSources.map((sources) => sources.length);
  const projectSourceMetadata = projectSources.map(({ path, layer }) => ({ path, layer, text: "" }));
  const extensionSourceMetadata = extensionSources.map((sources) =>
    sources.map(({ path, layer }) => ({ path, layer, text: "" })));
  const projectHotkeyMetadata = projectHotkey
    ? { path: projectHotkey.path, layer: projectHotkey.layer, text: "" }
    : null;
  const extensionHotkeyMetadata = extensionHotkeys.map((hotkey) =>
    hotkey ? { path: hotkey.path, layer: hotkey.layer, text: "" } : undefined);
  const hasProjectHotkey = projectHotkey !== null;
  const extensionHotkeyPresence = extensionHotkeys.map((hotkey) => Boolean(hotkey));
  const { sources: _projectSources, hotkeySource: _projectHotkey, ...projectMetadata } = project;
  const projectTemplate: ProgramBundle = {
    ...projectMetadata,
    sources: projectSourceMetadata,
    ...(projectHotkeyMetadata ? { hotkeySource: projectHotkeyMetadata } : {}),
    debugMode,
  };
  const buildExtensions: readonly LoadedExtension[] = extensions.map((extension, index) => {
    const { sources: _extensionSources, hotkeySource: _extensionHotkey, ...extensionBundleMetadata } = extension.bundle;
    return {
      provider: extension.provider,
      packagePath: extension.packagePath,
      manifest: extension.manifest,
      rawSources: extensionSourceMetadata[index]!,
      ...(extensionHotkeyMetadata[index] ? { rawHotkeySource: extensionHotkeyMetadata[index] } : {}),
      bundle: {
        ...extensionBundleMetadata,
        sources: extensionSourceMetadata[index]!,
        ...(extensionHotkeyMetadata[index] ? { hotkeySource: extensionHotkeyMetadata[index] } : {}),
      },
      overlay: { raw: [], memory: [], changedPaths: new Set() },
      directives: [],
      ...(extension.scanReceipt ? { scanReceipt: extension.scanReceipt } : {}),
      ...(extension.scanInventory ? { scanInventory: extension.scanInventory } : {}),
    };
  });
  const raw = [
    ...projectSources,
    ...extensionSources.flat(),
    ...(projectHotkey ? [projectHotkey] : []),
    ...extensionHotkeys.flatMap((source) => source ? [source] : []),
  ];
  const rawIndexes = Array.from({ length: projectHotkeyIndex }, (_, index) => index);
  const runtimeProjectHotkey = projectHotkey
    ? { ...projectHotkey, layer: ranks.project(projectHotkey.layer) }
    : null;
  const runtimeExtensionHotkeys = extensionHotkeys.map((hotkey, index) =>
    hotkey
      ? { ...hotkey, layer: ranks.extension(index) }
      : undefined,
  );
  let activeHotkey = runtimeProjectHotkey ?? undefined;
  for (const hotkey of runtimeExtensionHotkeys) {
    activeHotkey = selectHotkey(activeHotkey, hotkey);
  }
  const hotkeyRawIndexes = new Map<ProgramSource, number>();
  if (runtimeProjectHotkey) hotkeyRawIndexes.set(runtimeProjectHotkey, projectHotkeyIndex);
  let hotkeyIndex = projectHotkeyIndex + Number(Boolean(projectHotkey));
  for (const hotkey of runtimeExtensionHotkeys) {
    if (hotkey) hotkeyRawIndexes.set(hotkey, hotkeyIndex++);
  }
  if (activeHotkey) rawIndexes.push(hotkeyRawIndexes.get(activeHotkey)!);
  const rawOnlyIndexes = [...hotkeyRawIndexes]
    .filter(([source]) => source !== activeHotkey)
    .map(([, index]) => index);
  const targets: EditorSourceTarget[] = [
    ...projectSources.map((source) =>
      sourceTarget(projectProvider, source, `Project · ${projectProvider.kind}`),
    ),
    ...extensionSources.flatMap((sources, index) => {
      const extension = extensions[index]!;
      return sources.map((source) => sourceTarget(
        extension.provider,
        source,
        `Extension ${extension.manifest.name} · ${extension.provider.kind}`,
      ));
    }),
    ...(projectHotkey
      ? [sourceTarget(projectProvider, projectHotkey, `Project · ${projectProvider.kind}`)]
      : []),
    ...extensionHotkeys.flatMap((hotkey, index) => {
      if (!hotkey) return [];
      const extension = extensions[index]!;
      return [sourceTarget(
        extension.provider,
        hotkey,
        `Extension ${extension.manifest.name} · ${extension.provider.kind}`,
      )];
    }),
  ];
  const workspace = {
    rawIndexes,
    rawOnlyIndexes,
    targets,
    createRawReader(sources, memory, signal) {
      const retainedSources = sources.length === memory.length && sources.every((source, i) => source.text === memory[i]?.text);
      return createEditorSourceReader(sources, signal, { retainedSources });
    },
    build(candidateRaw, report?: ExtensionReport) {
      let offset = projectSourceCount;
      const extensionRawSources = extensionSourceCounts.map((count) => {
        const candidate = candidateRaw
          .slice(offset, offset + count)
          .map(cloneProgramSource);
        offset += count;
        return candidate;
      });
      const candidateProject: ProgramBundle = {
        ...projectTemplate,
        sources: candidateRaw.slice(0, projectSourceCount).map(cloneProgramSource),
        ...(hasProjectHotkey
          ? { hotkeySource: cloneProgramSource(candidateRaw[offset++] ?? projectHotkeyMetadata!) }
          : {}),
      };
      const extensionRawHotkeys = extensionHotkeyPresence.map((present, index) =>
        present ? cloneProgramSource(candidateRaw[offset++] ?? extensionHotkeyMetadata[index]!) : undefined);
      return buildExtensions.length
        ? applyExtensionsSources(
            candidateProject,
            buildExtensions,
            extensionRawSources,
            extensionRawHotkeys,
            report,
          )
        : candidateProject;
    },
  } satisfies EditorSourceWorkspace;
  const report: ExtensionReport = { patches: [], warnings: [] };
  const bundle = workspace.build(raw, report);
  const rawReader = await workspace.createRawReader(raw, bundleSources(bundle), signal);
  return { workspace: { ...workspace, rawMetadata: rawReader.metadata, rawReader }, bundle, report };
}

function cloneProgramSource(source: ProgramSource): ProgramSource {
  return { ...source };
}
