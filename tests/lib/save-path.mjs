const encodedAscii = (value) => {
  const codes = new Set([value.toLowerCase(), value.toUpperCase()]
    .map((char) => `%${char.charCodeAt(0).toString(16).padStart(2, "0")}`));
  return `(?:${escapeRegExp(value)}|${[...codes].join("|")})`;
};

const encodedToken = (value) => [...value].map(encodedAscii).join("");
const encodedDigit = "(?:[0-9]|%3[0-9])";
const slash = "(?:/|%2f)";
const segmentEnd = `(?:${slash}|[?#]|$)`;
const dot = "(?:\\.|%2e)";

const SAV = encodedToken("sav");
const GLOBAL = encodedToken("global");
const SAVE = `${encodedToken("save")}${encodedDigit}+`;
const SAVE_EXTENSION = `(?:${encodedToken("sav")}|${encodedToken("dat")}|${encodedToken("esav")}|${encodedToken("rsav")})`;
const GZ = `${dot}${encodedToken("gz")}`;

export const SAVE_PATH_URL_PATTERN = new RegExp(
  `^[^?#]*${slash}(?:${SAV}${segmentEnd}`
    + `|(?:${GLOBAL}|${SAVE})${dot}${SAVE_EXTENSION}(?:${GZ})?(?:[?#]|$))`,
  "i",
);

export function isSavePath(path) {
  return /(?:^|\/)sav(?:\/|$)/i.test(path)
    || /(?:^|\/)(?:global|save\d+)\.(?:sav|dat|esav|rsav)(?:\.gz)?$/i.test(path);
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
