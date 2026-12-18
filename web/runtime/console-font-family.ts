export function consoleFontFamily(name: string): string {
  return `var(--brera-font-force, ${JSON.stringify(name)}, var(--brera-font-override, "Brera Era Mono", ui-monospace, monospace))`;
}
