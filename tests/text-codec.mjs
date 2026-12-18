import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/text-codec-test.mjs";
await build({
  entryPoints: ["web/runtime/text-codec.ts"],
  bundle: true,
  format: "esm",
  platform: "browser",
  outfile,
});
const { decodeProjectText, detectTextEncoding, encodeEditedText } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);

const utf16le = new Uint8Array([0xff, 0xfe, 0x41, 0x00, 0x42, 0x30]);
const utf16be = new Uint8Array([0xfe, 0xff, 0x00, 0x41, 0x30, 0x42]);
const utf32le = new Uint8Array([0xff, 0xfe, 0x00, 0x00, 0x41, 0x00, 0x00, 0x00, 0x00, 0xf6, 0x01, 0x00]);
assert.equal(detectTextEncoding(utf16le), "utf16le");
assert.equal(decodeProjectText(utf16le), "Aあ");
assert.equal(decodeProjectText(utf16be), "Aあ");
assert.equal(decodeProjectText(utf32le), "A😀");
for (const marker of [[0xef, 0xbb, 0xbf], [0xff, 0xfe], [0xfe, 0xff], [0xff, 0xfe, 0x00, 0x00], [0x00, 0x00, 0xfe, 0xff]]) {
  const original = Uint8Array.from(marker);
  for (const text of ["A\n", "\ufeffA\n"]) {
    const encoded = encodeEditedText(original, text);
    assert.equal(decodeProjectText(encoded), text);
    assert.deepEqual(encodeEditedText(encoded, decodeProjectText(encoded)), encoded);
  }
}
for (const prefix of [[0xff, 0xfe, 0x00, 0x00], [0x00, 0x00, 0xfe, 0xff]]) {
  const original = Uint8Array.from(prefix);
  const text = `\ufeff${"a".repeat(8190)}\ufeff😀${"b".repeat(8193)}𐐷`;
  assert.equal(decodeProjectText(encodeEditedText(original, text)), text);
  assert.throws(() => encodeEditedText(original, "\ud800"), /invalid code point/);
  assert.throws(() => encodeEditedText(original, "\udc00"), /invalid code point/);
  for (const value of [0xd800, 0x110000]) {
    const invalid = new Uint8Array(8);
    invalid.set(prefix);
    new DataView(invalid.buffer).setUint32(4, value, prefix[0] === 0xff);
    assert.throws(() => decodeProjectText(invalid), /invalid code point/);
  }
}
const extensionBytes = Uint8Array.of(0x81, 0xa0, 0xa0, 0xfd, 0xfe, 0xff, 0x80);
assert.equal(decodeProjectText(extensionBytes), "□\uf8f0\uf8f1\uf8f2\uf8f3\u0080");
assert.equal(decodeProjectText(Uint8Array.of(0xc2, 0xa1)), "¡");
assert.equal(decodeProjectText(Uint8Array.of(0xa0, 0xfd, 0xfe, 0xff)), "\uf8f0\uf8f1\uf8f2\uf8f3");
assert.throws(() => decodeProjectText(Uint8Array.of(0x81, 0xfd)));
assert.throws(() => decodeProjectText(Uint8Array.of(0x81)));
assert.equal(decodeProjectText(Uint8Array.of(0xa0, 0xa0, 0xa0)), "\uf8f0\uf8f0\uf8f0");
assert.throws(
  () => decodeProjectText(new Uint8Array([0xff, 0xfe, 0x00, 0x00, 0x41])),
  /divisible by four/,
);

const edited = encodeEditedText(utf16be, "B\n");
assert.deepEqual([...edited.slice(0, 2)], [0xfe, 0xff]);
assert.equal(decodeProjectText(edited), "B\n");

const crOnly = encodeEditedText(new TextEncoder().encode("old\rold\r"), "new\nline\n");
assert.equal(new TextDecoder().decode(crOnly), "new\rline\r");

const NativeTextDecoder = globalThis.TextDecoder;
let decodes = 0;
globalThis.TextDecoder = class extends NativeTextDecoder {
  decode(...args) {
    decodes += 1;
    return super.decode(...args);
  }
};
try {
  const original = new TextEncoder().encode("existing\ntext");
  assert.equal(decodeProjectText(original), "existing\ntext");
  assert.equal(decodes, 1);
  decodes = 0;
  encodeEditedText(original, "edited\ntext");
  assert.equal(decodes, 1);
  decodes = 0;
  assert.equal(decodeProjectText(Uint8Array.of(0x82, 0xa0)), "\u3042");
  assert.equal(decodes, 2);
} finally {
  globalThis.TextDecoder = NativeTextDecoder;
}

console.log("text codec ok");
