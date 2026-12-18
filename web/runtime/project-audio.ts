export interface AudioHandle {
  audio: HTMLAudioElement;
  url: string;
  cancelled: boolean;
  released: boolean;
  ended: (() => void) | null;
  cancelPlay: (() => void) | null;
  source?: AudioBufferSourceNode;
  gain?: GainNode;
  releaseBuffer?: () => void;
}

export const MAX_SOUND_CHANNELS = 10;

export function stopAudio(handle: AudioHandle): void {
  if (handle.cancelled) return;
  handle.cancelPlay?.();
  handle.cancelPlay = null;
  if (handle.source) {
    try { handle.source.stop(); } catch { /* The source may already have ended. */ }
  }
  handle.audio.pause();
  handle.audio.removeAttribute("src");
  releaseAudio(handle);
}

export function releaseAudio(handle: AudioHandle): void {
  if (handle.released) return;
  handle.cancelled = true;
  if (handle.ended) handle.audio.removeEventListener("ended", handle.ended);
  if (handle.source) {
    handle.source.onended = null;
    handle.source.disconnect();
    delete handle.source;
  }
  handle.gain?.disconnect();
  delete handle.gain;
  handle.releaseBuffer?.();
  delete handle.releaseBuffer;
  if (handle.url) URL.revokeObjectURL(handle.url);
  handle.released = true;
}

export function setAudioVolume(handle: AudioHandle, value: number): void {
  handle.audio.volume = value;
  if (handle.gain) handle.gain.gain.value = value;
}

export function volume(value: bigint | number | null): number {
  return Math.max(0, Math.min(100, int32(value ?? 100))) / 100;
}

export function soundRepeat(value: bigint | number | null): number {
  const repeat = integer(value ?? 1);
  return int32(repeat < 1n ? 1n : repeat);
}

export function wavDecodedSamples(data: Uint8Array, outputRate: number): number | null {
  if (data.length < 12 || !Number.isFinite(outputRate) || outputRate <= 0) return null;
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const tag = (offset: number) => String.fromCharCode(...data.subarray(offset, offset + 4));
  if (tag(0) !== "RIFF" || tag(8) !== "WAVE") return null;
  const end = view.getUint32(4, true) + 8;
  if (end > data.length || end < 12) return null;
  let format: { channels: number; rate: number; alignment: number } | null = null;
  let dataBytes: number | null = null;
  for (let offset = 12; offset + 8 <= end;) {
    const size = view.getUint32(offset + 4, true);
    const start = offset + 8;
    if (size + (size & 1) > end - start) return null;
    const name = tag(offset);
    if (name === "fmt ") {
      if (format || size < 16) return null;
      let encoding = view.getUint16(start, true);
      const channels = view.getUint16(start + 2, true);
      const rate = view.getUint32(start + 4, true);
      const alignment = view.getUint16(start + 12, true);
      const bits = view.getUint16(start + 14, true);
      if (encoding === 0xfffe) {
        if (size < 40 || view.getUint16(start + 16, true) < 22 || view.getUint16(start + 16, true) > size - 18) return null;
        const validBits = view.getUint16(start + 18, true);
        const suffix = [0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
        if (validBits === 0 || validBits > bits || !suffix.every((byte, index) => data[start + 28 + index] === byte)) return null;
        if (channels > 2) {
          const channelMask = view.getUint32(start + 20, true);
          if (channelMask !== 0 &&
            ((channelMask & ~0x3ffff) !== 0 || channelMask.toString(2).replaceAll("0", "").length !== channels)) return null;
        }
        encoding = view.getUint32(start + 24, true);
      }
      if ((encoding !== 1 && encoding !== 3) || channels < 1 || channels > 18 || rate === 0 ||
        ![8, 16, 24, 32, 64].includes(bits) || (encoding === 3 && bits !== 32 && bits !== 64) ||
        alignment !== channels * (bits / 8)) return null;
      format = { channels, rate, alignment };
    } else if (name === "data" && dataBytes === null) dataBytes = size;
    offset = start + size + (size & 1);
  }
  if (!format || dataBytes === null || dataBytes % format.alignment !== 0) return null;
  const frames = dataBytes / format.alignment;
  return Math.floor(frames * outputRate / format.rate) * format.channels;
}

function int32(value: bigint | number): number {
  return Number(BigInt.asIntN(32, integer(value)));
}

function integer(value: bigint | number): bigint {
  return typeof value === "bigint" ? value : BigInt(Math.trunc(value));
}

export function audioMime(path: string): string {
  const extension = path.split(".").pop()?.toLowerCase();
  return (
    {
      mp3: "audio/mpeg",
      ogg: "audio/ogg",
      wav: "audio/wav",
      m4a: "audio/mp4",
      flac: "audio/flac",
    }[extension ?? ""] ?? "application/octet-stream"
  );
}
