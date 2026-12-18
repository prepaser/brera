function simpleUpper(value: string): string {
  const mapped = value.toUpperCase();
  return Array.from(mapped).length === 1 ? mapped : value;
}

function invariantUpper(value: string): string {
  const point = value.codePointAt(0) ?? 0;
  if (point === 0x0131) return value;
  if (
    (point >= 0x1f80 && point <= 0x1f87) ||
    (point >= 0x1f90 && point <= 0x1f97) ||
    (point >= 0x1fa0 && point <= 0x1fa7)
  ) return String.fromCodePoint(point + 8);
  if (point === 0x1fb3) return "\u1fbc";
  if (point === 0x1fc3) return "\u1fcc";
  if (point === 0x1ff3) return "\u1ffc";
  if (point === 0xa7cf || point === 0xa7d3 || point === 0xa7d5) {
    return String.fromCodePoint(point - 1);
  }
  if (point >= 0x16ebb && point <= 0x16ed3) {
    return String.fromCodePoint(point - 0x1b);
  }
  return simpleUpper(value);
}

export function spriteKey(value: string): string {
  if (!/[^\x00-\x7f]/u.test(value)) return value.toUpperCase();
  return Array.from(value, invariantUpper).join("");
}
