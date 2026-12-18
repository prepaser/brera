import { readSettingsStrict, SKIP_SETTINGS_UPDATE, updateSettings } from "./settings-store.js";
import type { ExtensionOverride } from "./extension.js";

const KEY = "extension-preferences-v1";
type Entries = readonly [string, ExtensionOverride][];
type Preferences = Record<string, Entries>;

function preferences(value: unknown): Preferences {
  if (value === null) return {};
  if (typeof value !== "object" || Array.isArray(value)) throw new Error("Invalid extension preferences");
  return value as Preferences;
}

function entries(value: unknown): Entries {
  if (!Array.isArray(value)) throw new Error("Invalid extension preferences");
  return value as Entries;
}

export async function readExtensionPreferences(key: string): Promise<Entries> {
  const current = preferences(await readSettingsStrict<unknown>(KEY));
  if (Object.hasOwn(current, key)) return entries(current[key]);
  const legacy = await readSettingsStrict<unknown>(key);
  return legacy === null ? [] : entries(legacy);
}

export async function writeExtensionPreferences(
  values: readonly (readonly [string, Entries])[], signal: AbortSignal,
): Promise<void> {
  signal.throwIfAborted();
  const changes = await Promise.all(values.map(async ([key, value]) => {
    const legacy = value.length ? null : await readSettingsStrict<unknown>(key);
    signal.throwIfAborted();
    return { key, value, hasLegacy: legacy !== null && entries(legacy).length > 0 };
  }));
  await updateSettings<Preferences>(KEY, (value) => {
    signal.throwIfAborted();
    const current = preferences(value);
    const next = { ...current };
    let changed = false;
    for (const { key, value, hasLegacy } of changes) {
      if (value.length || hasLegacy) {
        next[key] = value;
        changed = true;
      } else if (Object.hasOwn(next, key)) {
        delete next[key];
        changed = true;
      }
    }
    return changed ? next : SKIP_SETTINGS_UPDATE;
  }, signal);
}
