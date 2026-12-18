const BOM = Uint8Array.of(0xef, 0xbb, 0xbf);

export interface OutputLogInfo {
  title: string;
  version: string;
  patchVersions?: readonly string[];
}

export function outputLogBytes(
  body: string,
  hideInfo: boolean,
  info: OutputLogInfo = { title: "", version: "" },
): Uint8Array {
  const variant = info.title ? `${info.title}${info.version ? ` ${info.version}` : ""}` : "Undefined";
  const patches = info.patchVersions?.length
    ? ["Patch version", info.patchVersions.join("+")]
    : [];
  const header = hideInfo
    ? ""
    : [
        "Environment information",
        "Brera",
        "",
        "Variant",
        variant,
        ...patches,
        "",
        "Log",
        "",
      ].join("\r\n");
  const encoded = new TextEncoder().encode(`${header}${body}`);
  const data = new Uint8Array(BOM.length + encoded.length);
  data.set(BOM);
  data.set(encoded, BOM.length);
  return data;
}
