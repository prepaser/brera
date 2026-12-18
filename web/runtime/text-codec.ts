export type TextEncoding = "utf8" | "utf8Bom" | "utf16le" | "utf16be" | "utf32le" | "utf32be" | "shiftJis";

export function decodeProjectText(bytes: Uint8Array): string {
  return decodeText(bytes).text;
}

function decodeText(bytes: Uint8Array): { encoding: TextEncoding; text: string } {
  const encoding = bomEncoding(bytes);
  if (!encoding) {
    try {
      return { encoding: "utf8", text: new TextDecoder("utf-8", { fatal: true }).decode(bytes) };
    } catch {
      return { encoding: "shiftJis", text: decodeCp932(bytes) };
    }
  }
  let text: string;
  switch (encoding) {
    case "utf8Bom":
      text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes.subarray(3));
      break;
    case "utf16le":
      text = new TextDecoder("utf-16le", { fatal: true, ignoreBOM: true }).decode(bytes.subarray(2));
      break;
    case "utf16be":
      text = new TextDecoder("utf-16be", { fatal: true, ignoreBOM: true }).decode(bytes.subarray(2));
      break;
    case "utf32le":
      text = decodeUtf32(bytes.subarray(4), true);
      break;
    case "utf32be":
      text = decodeUtf32(bytes.subarray(4), false);
      break;
  }
  return { encoding, text };
}

function decodeCp932(bytes: Uint8Array): string {
  const decoder = new TextDecoder("shift_jis", { fatal: true });
  try {
    return decoder.decode(bytes);
  } catch {
    // Retry the code page's extra single-byte characters below.
  }
  const chunks: string[] = [];
  const parts: string[] = [];
  const append = (part: string): void => {
    parts.push(part);
    if (parts.length === 1024) chunks.push(parts.splice(0).join(""));
  };
  let start = 0;
  for (let index = 0; index < bytes.length; index += 1) {
    const byte = bytes[index]!;
    if ((byte >= 0x81 && byte <= 0x9f) || (byte >= 0xe0 && byte <= 0xfc)) {
      index += 1;
      continue;
    }
    if (byte === 0x80 || byte === 0xa0 || byte >= 0xfd) {
      if (start < index) append(decoder.decode(bytes.subarray(start, index)));
      append(String.fromCharCode(byte === 0x80 ? 0x80 : byte === 0xa0 ? 0xf8f0 : 0xf8f1 + byte - 0xfd));
      start = index + 1;
    }
  }
  if (start < bytes.length) append(decoder.decode(bytes.subarray(start)));
  chunks.push(parts.join(""));
  return chunks.join("");
}

export function encodeEditedText(original: Uint8Array, text: string): Uint8Array {
  const { encoding, text: decoded } = decodeText(original);
  const newline = decoded.includes("\r\n")
    ? "\r\n"
    : decoded.includes("\r") && !decoded.includes("\n")
      ? "\r"
      : "\n";
  const normalized = text.replace(/\r\n?/g, "\n").replaceAll("\n", newline);
  switch (encoding) {
    case "utf16le":
      return encodeUtf16(normalized, true);
    case "utf16be":
      return encodeUtf16(normalized, false);
    case "utf32le":
      return encodeUtf32(normalized, true);
    case "utf32be":
      return encodeUtf32(normalized, false);
    case "utf8":
      return new TextEncoder().encode(normalized);
    case "utf8Bom":
    case "shiftJis":
      return withPrefix([0xef, 0xbb, 0xbf], new TextEncoder().encode(normalized));
  }
}

export function detectTextEncoding(bytes: Uint8Array): TextEncoding {
  const encoding = bomEncoding(bytes);
  if (encoding) return encoding;
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return "utf8";
  } catch {
    return "shiftJis";
  }
}

function bomEncoding(bytes: Uint8Array): "utf8Bom" | "utf16le" | "utf16be" | "utf32le" | "utf32be" | null {
  if (startsWith(bytes, [0xef, 0xbb, 0xbf])) return "utf8Bom";
  if (startsWith(bytes, [0xff, 0xfe, 0x00, 0x00])) return "utf32le";
  if (startsWith(bytes, [0x00, 0x00, 0xfe, 0xff])) return "utf32be";
  if (startsWith(bytes, [0xff, 0xfe])) return "utf16le";
  if (startsWith(bytes, [0xfe, 0xff])) return "utf16be";
  return null;
}

function decodeUtf32(bytes: Uint8Array, littleEndian: boolean): string {
  if (bytes.length % 4 !== 0) throw new TypeError("UTF-32 byte length is not divisible by four");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const parts: string[] = [];
  const units = new Uint16Array(8192);
  const nativeLittleEndian = new Uint8Array(Uint16Array.of(1).buffer)[0] === 1;
  const decoder = new TextDecoder(nativeLittleEndian ? "utf-16le" : "utf-16be", { fatal: true, ignoreBOM: true });
  const unitBytes = new Uint8Array(units.buffer);
  let length = 0;
  for (let offset = 0; offset < bytes.length; offset += 4) {
    const codepoint = view.getUint32(offset, littleEndian);
    if (codepoint > 0x10ffff || (codepoint >= 0xd800 && codepoint <= 0xdfff)) {
      throw new TypeError("UTF-32 contains an invalid code point");
    }
    if (length >= units.length - 1) {
      parts.push(decoder.decode(unitBytes.subarray(0, length * 2)));
      length = 0;
    }
    if (codepoint <= 0xffff) {
      units[length++] = codepoint;
    } else {
      const supplementary = codepoint - 0x10000;
      units[length++] = 0xd800 + (supplementary >> 10);
      units[length++] = 0xdc00 + (supplementary & 0x3ff);
    }
  }
  if (length > 0) parts.push(decoder.decode(unitBytes.subarray(0, length * 2)));
  return parts.join("");
}

function encodeUtf16(text: string, littleEndian: boolean): Uint8Array {
  const output = new Uint8Array(2 + text.length * 2);
  output.set(littleEndian ? [0xff, 0xfe] : [0xfe, 0xff]);
  const view = new DataView(output.buffer);
  for (let index = 0; index < text.length; index += 1) {
    view.setUint16(2 + index * 2, text.charCodeAt(index), littleEndian);
  }
  return output;
}

function encodeUtf32(text: string, littleEndian: boolean): Uint8Array {
  let count = 0;
  for (let index = 0; index < text.length; index += 1) {
    const unit = text.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const low = text.charCodeAt(++index);
      if (!(low >= 0xdc00 && low <= 0xdfff)) throw new TypeError("UTF-32 contains an invalid code point");
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      throw new TypeError("UTF-32 contains an invalid code point");
    }
    count += 1;
  }
  const output = new Uint8Array(4 + count * 4);
  output.set(littleEndian ? [0xff, 0xfe, 0x00, 0x00] : [0x00, 0x00, 0xfe, 0xff]);
  const view = new DataView(output.buffer);
  let offset = 4;
  for (let index = 0; index < text.length; index += 1) {
    const value = text.codePointAt(index)!;
    view.setUint32(offset, value, littleEndian);
    if (value > 0xffff) index += 1;
    offset += 4;
  }
  return output;
}

function withPrefix(prefix: readonly number[], body: Uint8Array): Uint8Array {
  const output = new Uint8Array(prefix.length + body.length);
  output.set(prefix);
  output.set(body, prefix.length);
  return output;
}

function startsWith(bytes: Uint8Array, prefix: readonly number[]): boolean {
  return prefix.every((value, index) => bytes[index] === value);
}
