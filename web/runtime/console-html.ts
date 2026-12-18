import type { RuntimeValue } from "./protocol.js";
import type { ConsoleLine, ConsoleSegment } from "./console-types.js";

export function inputText(value: RuntimeValue): string {
  return value.type === "empty" ? "" : String(value.value);
}

export function lineHtml(line: ConsoleLine, wrapper: boolean): string {
  const html = segmentsHtml(line.segments);
  if (!wrapper) return html;
  return `<p align='${line.alignment.toLowerCase()}'><nobr>${html}</nobr></p>`;
}

export function segmentsHtml(segments: readonly ConsoleSegment[]): string {
  let html = "";
  for (let index = 0; index < segments.length;) {
    const segment = segments[index++]!;
    if (segment.buttonGroup === undefined || segment.input === undefined) {
      html += segmentHtml(segment);
      continue;
    }
    let content = segmentHtml(segment, true);
    while (index < segments.length && segments[index]?.buttonGroup === segment.buttonGroup) {
      content += segmentHtml(segments[index++]!, true);
    }
    html += wrapInput(content, segment);
  }
  return html;
}

function segmentHtml(segment: ConsoleSegment, grouped = false): string {
  let content: string;
  if (segment.division) {
    const lines = segment.division.lines.map((line) => lineHtml(line, false)).join("\r\n");
    content = `${segment.division.head}${lines}${lines ? "\r\n" : ""}</div>`;
  } else if (segment.image || segment.rectangle) {
    content = segment.text;
  } else if (segment.space) {
    const suffix = segment.space.pixels ? "px" : "";
    content = `<shape type='space' param='${segment.space.value}${suffix}'>`;
  } else {
    content = escapeHtml(segment.text);
    const style = segment.style ?? 0;
    if (style & 1) content = `<b>${content}</b>`;
    if (style & 2) content = `<i>${content}</i>`;
    if (style & 8) content = `<u>${content}</u>`;
    if (style & 4) content = `<s>${content}</s>`;
    const attributes = [
      segment.font === undefined ? "" : ` face='${escapeHtml(segment.font)}'`,
      segment.color === undefined ? "" : ` color='#${hexColor(segment.color)}'`,
      segment.buttonColor === undefined
        ? ""
        : ` bcolor='#${hexColor(segment.buttonColor)}'`,
    ].join("");
    if (attributes) content = `<font${attributes}>${content}</font>`;
  }
  return grouped ? content : wrapInput(content, segment);
}

function wrapInput(content: string, segment: ConsoleSegment): string {
  const title =
    segment.tooltip === undefined ? "" : ` title='${escapeHtml(segment.tooltip.content)}'`;
  const position = segment.position === undefined ? "" : ` pos='${segment.position}'`;
  if (segment.input === undefined) {
    return title || position || segment.plain
      ? `<nonbutton${title}${position}>${content}</nonbutton>`
      : content;
  }
  return `<button value='${escapeHtml(inputText(segment.input))}'${title}${position}>${content}</button>`;
}

function escapeHtml(value: string): string {
  return value.replace(
    /[&<>"']/g,
    (character) =>
      ({
        "&": "&amp;",
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "'": "&apos;",
      })[character] ?? character,
  );
}


export function hexColor(value: number): string {
  return (value & 0xffffff).toString(16).padStart(6, "0").toUpperCase();
}
