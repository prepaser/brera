export function takePacketBuffer(bytes: Uint8Array): ArrayBuffer {
  const buffer = bytes.buffer;
  if (buffer instanceof ArrayBuffer && bytes.byteOffset === 0) {
    if (buffer.byteLength === bytes.byteLength) return buffer;
    const transferable = buffer as ArrayBuffer & { transferToFixedLength?(length: number): ArrayBuffer };
    if (typeof transferable.transferToFixedLength === "function") {
      return transferable.transferToFixedLength(bytes.byteLength);
    }
  }
  return bytes.slice().buffer;
}
