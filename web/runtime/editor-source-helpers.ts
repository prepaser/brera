import type { ProgramBundle, ProgramSource } from "./protocol.js";

export function cloneSources(sources: readonly ProgramSource[]): ProgramSource[] {
  return sources.map((source) => ({ ...source }));
}

export function cloneBundle(bundle: ProgramBundle): ProgramBundle {
  return {
    ...bundle,
    sources: cloneSources(bundle.sources),
    ...(bundle.hotkeySource ? { hotkeySource: { ...bundle.hotkeySource } } : {}),
    ...(bundle.dataFiles
      ? { dataFiles: bundle.dataFiles.map((file) => ({ ...file })) }
      : {}),
  };
}

export function bundleSources(bundle: ProgramBundle): ProgramSource[] {
  return bundle.hotkeySource
    ? [...bundle.sources, bundle.hotkeySource]
    : [...bundle.sources];
}
