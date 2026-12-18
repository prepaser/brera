import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const cases = [
  ['STRCOUNT("😀", ".")', "2"],
  ['REPLACE("😀", ".", "x")', "xx"],
  ['STRCOUNT("😀😀", "😀")', "2"],
  ['REPLACE("😀😀", "😀", "x")', "xx"],
  ['ALLSAMES(REPLACE("😀", "(.)", "$1"), "😀")', "1"],
  ['ALLSAMES(REPLACE(UNICODE(0xD800), "not-found", "x"), UNICODE(0xD800))', "1"],
  ['ALLSAMES(REPLACE(UNICODE(0xDC00), "not-found", "x"), UNICODE(0xDC00))', "1"],
  ['STRCOUNT(UNICODE(0xD800), "�")', "0"],
  ['ALLSAMES(REPLACE("a", "a", UNICODE(0xD800)), UNICODE(0xD800))', "1"],
  [`STRCOUNT("${String.fromCodePoint(0xF0000)}", ".")`, "2"],
  ['STRCOUNT(UNICODE(0xD800), UNICODE(92) + "uD800")', "1"],
  ['STRCOUNT("abc", UNICODE(92) + "uD800")', "0"],
  ['STRCOUNT(UNICODE(0xD800), UNICODE(92) + "p{Cs}")', "1"],
  ['STRCOUNT(UNICODE(0xD800), UNICODE(92) + "p{Co}")', "0"],
  ['STRCOUNT(UNICODE(0xD800), UNICODE(92) + "p{C}")', "1"],
  ['STRCOUNT(UNICODE(0xD800), UNICODE(92) + "P{Cs}")', "0"],
  ['STRCOUNT(UNICODE(0xD800) + UNICODE(0xE000), "[" + UNICODE(92) + "uD800-" + UNICODE(92) + "uE000]")', "2"],
  ['STRCOUNT("a😀b", UNICODE(92) + "b")', "4"],
  ['STRCOUNT("abc😀", UNICODE(92) + "p{L}")', "3"],
  ['REPLACE("abc123def", "([0-9]+)", "<$&>|$`|$\'|$+|$_|$$")', "abc<123>|abc|def|123|abc123def|$def"],
  ['TOINT("1e-9223372036854775808")', "1"],
  ['TOINT("1e4294967296")', "1"],
  ['TOINT("0x1p10")', "65536"],
  ['TOINT("0b1p10")', "4"],
  ['STRCOUNT(EMOJI, ".")', "2"],
  ['REPLACE(EMOJI, ".", "x", 0)', "xx"],
  ['ALLSAMES(REPLACE(RAW, "not-found", "x", 2), RAW)', "1"],
  ['REPLACE(EMOJI, ".", REPL, 1)', "ab"],
  ['REGEXPMATCH(EMOJI, "(.)", 1)', "2"],
  ['ALLSAMES(RESULTS:0, UNICODE(0xD83D))', "1"],
  ['FINDELEMENT(NAMES, ".", 0, 1, 1)', "-1"],
  ['FINDELEMENT(NAMES, UNICODE(0xD800), 0, 4, 1)', "1"],
  ['FINDELEMENT(NAMES, UNICODE(0xDC00), 0, 4, 1)', "2"],
  ['FINDLASTELEMENT(NAMES, UNICODE(0xD800), 0, 4, 0)', "1"],
  ['STRCOUNT("aeioubcdf-", "[a-z-[aeiou]]")', "4"],
  ['STRCOUNT("[[]", "[[]")', "2"],
  ['STRCOUNT("abcde", "[a-z-[aeiou-[e]]]")', "4"],
  ['STRCOUNT("abcde!", "[^a-z-[aeiou]]")', "1"],
  ['STRCOUNT("abcde", "[a-z-[^aeiou]]")', "2"],
  ['STRCOUNT("a[", "[a[]")', "2"],
  ['STRFINDU(EMOJI, CHARATU(EMOJI, 1))', "1"],
  ['STRFINDU(UNICODE(0xD800), UNICODE(0xDC00))', "-1"],
  ['STRFIND(UNICODE(0xD800), UNICODE(0xDC00))', "-1"],
  ['STRFIND(EMOJI + "X", "X", 2)', "2"],
  ['STRFIND(EMOJI, CHARATU(EMOJI, 1), 1)', "1"],
  ['STRFINDU("A" + EMOJI + "B", "B", 2)', "3"],
  ['STRFINDU("A" + EMOJI + "B", CHARATU(EMOJI, 1), 2)', "2"],
  ['UNICODEBYTE(EMOJI)', "128512"],
  ['UNICODEBYTE(UNICODE(0xDC00))', "65533"],
  ['UNICODEBYTE(UNICODE(0xD800) + "A")', "65533"],
  ['UNICODEBYTE("A" + UNICODE(0xD800))', "65"],
  ['UNICODEBYTE(UNICODE(0xD800) + UNICODE(0xD800))', "65533"],
  ['STRLENS(EMOJI)', "2"],
  ['STRLENS("A" + EMOJI + "B")', "4"],
  ['STRLENS(UNICODE(0xD800))', "1"],
  ['REPLACE("ab", "(?<name>a)(b)", "$1|${2}|${name}|$+")', "b|a|a|a"],
  ['REPLACE("ab", "(?<name>a)(b)", "$1|$2", 0)', "b|a"],
  ['STRCOUNT("abb", "(?<name>a)(b)" + UNICODE(92) + "1")', "1"],
  ['STRCOUNT("abb", "(?<name>a)(b)" + UNICODE(92) + "k<1>")', "1"],
  ['STRCOUNT("bc", "(?<name>a)?(b)(?(1)c|d)")', "1"],
  ['STRCOUNT("ab", "(?n)(a)(?<n>b)")', "1"],
  ['REPLACE("abc", "(?n:(a))(?<n>b)(c)", "$1|$2")', "c|b"],
  ['REPLACE("ab", "(?n)(a)(?-n)(b)", "$1")', "b"],
  ['REGEXPMATCH("ab", "(?<name>a)(b)", 1)', "1"],
  ['ALLSAMES(RESULTS:1, "b")', "1"],
  ['ALLSAMES(RESULTS:2, "a")', "1"],
  ['STRCOUNT(UNICODE(0x200C), UNICODE(92) + "w")', "0"],
  ['STRCOUNT(UNICODE(0x200C), UNICODE(92) + "W")', "1"],
  ['STRCOUNT(UNICODE(0x200C), "[" + UNICODE(92) + "w]")', "0"],
  ['STRCOUNT(UNICODE(0x200C), UNICODE(92) + "b")', "2"],
  ['STRCOUNT(UNICODE(0x0300) + UNICODE(0x203F), UNICODE(92) + "w")', "2"],
  ['STRCOUNT(UNICODE(0x0903) + UNICODE(0x20DD) + UNICODE(0x2160), UNICODE(92) + "w")', "0"],
  ['REPLACE("ab", "(?<x>a)|(?<x>b)", "${x}|$1")', "a|ab|b"],
  ['REPLACE("ba", "(?:(?<x>a)|(?<x>b))+", "${x}|$1")', "a|a"],
  ['REPLACE("ab", "(?<x>a(?<x>b))", "${x}")', "ab"],
  ['REPLACE("a", "(?<1>a)(b)?", "$1|${1}|$2")', "a|a|$2"],
  ['REPLACE("a", "(?<7>a)", "$1|$7|$+")', "$1|a|a"],
  ['STRCOUNT("baa", "^(?:(?<x>a)|(?<x>b))+" + UNICODE(92) + "k<x>$")', "1"],
  ['STRCOUNT("bab", "^(?:(?<x>a)|(?<x>b))+" + UNICODE(92) + "k<x>$")', "0"],
  ['REGEXPMATCH("a", "(?<7>a)", 1)', "1"],
  ['ALLSAMES(RESULTS:1, "a")', "1"],
  ['MATCH(NAMES, UNICODE(0xD801))', "0"],
  ['MATCH(NAMES, UNICODE(0xD800))', "1"],
  ['ALLSAMES(STRJOIN(NAMES, "", 1, 1), UNICODE(0xD800))', "1"],
  ['ALLSAMES(STRJOIN(NAMES, UNICODE(0xD801), 1, 2), UNICODE(0xD800) + UNICODE(0xD801) + UNICODE(0xDC00))', "1"],
];
const commands = [
  ['STRLEN EMOJI', "2"],
  ['STRLENFORM A😀B', "4"],
  ['STRLEN RAW', "1"],
  ['SPLIT UNICODE(0xD800)+UNICODE(44)+UNICODE(0xDC00), UNICODE(44), NAMES\nRESULT = ALLSAMES(NAMES:0, UNICODE(0xD800), UNICODE(0xD800)) && ALLSAMES(NAMES:1, UNICODE(0xDC00))', "1"],
  ['SPLIT UNICODE(0xD800), UNICODE(0xDC00), NAMES', "1"],
];
const sharedCases = JSON.parse(await readFile(new URL("./regex-shared-cases.json", import.meta.url), "utf8"));
const erbString = value => value.split("\\").map(part => JSON.stringify(part)).join(" + UNICODE(92) + ");
for (const [pattern, source, replacement, expected] of sharedCases) {
  cases.push([`REPLACE(${erbString(source)}, ${erbString(pattern)}, ${erbString(replacement)})`, expected]);
}

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  const result = await page.evaluate(async ({ expressions, commands }) => {
    const ops = [];
    let finish;
    const completed = new Promise(resolve => { finish = resolve; });
    const runtime = await Brera.createRuntime({ onEvent(event) {
      if (event.type === "outputBatch") ops.push(...event.ops);
      if (event.type === "halt" || event.type === "fault") finish(event);
    } });
    let timer;
    try {
      await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/TEST.ERB", layer: 0,
        text: `#DIMS EMOJI\n#DIMS RAW\n#DIMS REPL, 2\n#DIMS NAMES, 4\n@SYSTEM_TITLE\nEMOJI = "😀"\nRAW = UNICODE(0xD800)\nREPL:0 = "a"\nREPL:1 = "b"\nNAMES:0 = EMOJI\nNAMES:1 = UNICODE(0xD800)\nNAMES:2 = UNICODE(0xDC00)\nNAMES:3 = "�"\n${expressions.map(expression => `PRINTVL ${expression}`).join("\n")}\n${commands.map(command => `${command}\nPRINTVL RESULT`).join("\n")}\nRETURN\n` }] });
      await runtime.start();
      const event = await Promise.race([completed, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("string compatibility fixture timed out")), 10_000);
      })]);
      return { event, output: ops.map(op => op.op === "text" ? op.text : op.op === "newline" ? "\n" : "").join("") };
    } finally {
      clearTimeout(timer);
      await runtime.dispose();
    }
  }, { expressions: cases.map(([expression]) => expression), commands: commands.map(([command]) => command) });
  assert.equal(result.event.type, "halt", JSON.stringify(result.event));
  const lines = result.output.trimEnd().split("\n");
  assert.equal(lines.length, cases.length + commands.length, result.output);
  for (const [index, [expression, expected]] of [...cases, ...commands].entries()) {
    assert.equal(lines[index], expected, expression);
  }
  for (const expression of ['UNICODEBYTE(UNICODE(0xD800))', 'UNICODEBYTE("")']) {
    const event = await page.evaluate(async expression => {
      let finish;
      const completed = new Promise(resolve => { finish = resolve; });
      const runtime = await Brera.createRuntime({ onEvent(event) {
        if (event.type === "halt" || event.type === "fault") finish(event);
      } });
      let timer;
      try {
        await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/ERROR.ERB", layer: 0,
          text: `@SYSTEM_TITLE\nPRINTVL ${expression}\nRETURN\n` }] });
        await runtime.start();
        return await Promise.race([completed, new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error("UNICODEBYTE fixture timed out")), 10_000);
        })]);
      } finally { clearTimeout(timer); await runtime.dispose(); }
    }, expression);
    assert.equal(event.type, "fault", expression);
    assert.equal(event.fault.code, "E_BUILTIN_RANGE", expression);
  }
  console.log("UTF-16 regex and numeric compatibility browser ok");
} finally {
  await browser.close();
}
