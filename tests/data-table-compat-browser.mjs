import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const numericCases = JSON.parse(await readFile(new URL("./datatable-numeric-cases.json", import.meta.url), "utf8")).cases;

const bundle = await build({
  stdin: {
    contents: 'export { createRuntimeController, snapshotRuntime, restoreRuntime } from "./web/runtime/controller.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "DataTableTest",
  platform: "browser",
  define: { __BRERA_CORE_HASH__: '"data-table-compat-test"' },
});
const setup = `RESULT = DT_CREATE("db")
RESULT = DT_COLUMN_ADD("db", "Name")
RESULT = DT_ROW_ADD("db", "Name", "value")
RESULT = DT_ROW_ADD("db")`;
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  async function run(body, terminal = "halt", restore = false) {
    return page.evaluate(async ({ body, terminal, restore }) => {
      const ops = [];
      let finish;
      const completed = new Promise(resolve => { finish = resolve; });
      const runtime = DataTableTest.createRuntimeController({ onEvent(event) {
        if (event.type === "outputBatch") ops.push(...event.ops);
        if (event.type === terminal || event.type === "fault") finish(event);
      } });
      let timer;
      try {
        await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/DT.ERB", layer: 0,
          text: `@SYSTEM_TITLE\n${body}\n${terminal === "needInput" ? "INPUT" : ""}\nRETURN\n` }] });
        await runtime.start();
        const event = await Promise.race([completed, new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error("DataTable fixture timed out")), 10_000);
        })]);
        if (restore) {
          const snapshot = await DataTableTest.snapshotRuntime(runtime);
          await DataTableTest.restoreRuntime(runtime, snapshot);
        }
        return { event, output: ops.map(op => op.op === "text" ? op.text : op.op === "button" ? op.label : op.op === "newline" ? "\n" : "").join("") };
      } finally {
        clearTimeout(timer);
        await runtime.dispose();
      }
    }, { body, terminal, restore });
  }
  const normal = await run(`${setup}
PRINTVL DT_COLUMN_EXIST("db", "name") > 0
PRINTVL DT_COLUMN_ADD("db", "name")
PRINTSL DT_CELL_GETS("db", 0, "name")
PRINTVL DT_SELECT("db", "name = 'value '")
PRINTVL DT_SELECT("db", "Name LIKE 'valu_'")
PRINTVL DT_SELECT("db", "Name LIKE 'valu?'")
PRINTVL DT_SELECT("db", "Name NOT LIKE 'v%'")
PRINTVL DT_SELECT("db", "NOT (Name LIKE 'v%')")
PRINTVL DT_SELECT("db", "NOT (NOT (Name LIKE 'v%'))")
PRINTVL DT_SELECT("db", "Name LIKE '" + UNICODE(37) + "alu" + UNICODE(37) + "'")
RESULT = DT_ROW_ADD("db", "Name", "*")
PRINTVL DT_SELECT("db", "Name LIKE '[*]'")`);
  assert.equal(normal.event.type, "halt", JSON.stringify(normal.event));
  assert.equal(normal.output, "1\n0\nvalue\n1\n0\n0\n0\n0\n1\n1\n1\n");

  const invalidPattern = await run(`${setup}\nPRINTVL DT_SELECT("db", "Name LIKE 'v%ue'")`);
  assert.equal(invalidPattern.event.type, "fault", JSON.stringify(invalidPattern));
  const emptyPattern = await run(`RESULT = DT_CREATE("db")
RESULT = DT_COLUMN_ADD("db", "Name")
PRINTVL DT_SELECT("db", "Name LIKE 'v%ue'")
RESULT = DT_ROW_ADD("db")
PRINTVL DT_SELECT("db", "Name LIKE 'v%ue'")`);
  assert.equal(emptyPattern.event.type, "halt", JSON.stringify(emptyPattern));
  assert.equal(emptyPattern.output, "0\n0\n");
  const invalidColumn = await run(`${setup}\nPRINTVL DT_COLUMN_ADD("db", "required", "string", 0)`, "halt", true);
  assert.equal(invalidColumn.event.type, "fault", JSON.stringify(invalidColumn));
  assert.equal(invalidColumn.event.fault.code, "E_DT_NULL");
  const protectedId = await run(`${setup}\nRESULT = DT_ROW_ADD("db")\nPRINTVL DT_ROW_SET("db", RESULT, "ID", 99)`);
  assert.equal(protectedId.event.type, "fault", JSON.stringify(protectedId));

  const restored = await run(`${setup}\nRESULT = DT_COLUMN_ADD("db", "optional")`, "needInput", true);
  assert.equal(restored.event.type, "needInput", JSON.stringify(restored.event));
  const queries = await run(`${setup}
PRINTVL DT_SELECT("db", "SUBSTRING(Name, 2, 99) = 'alue'")
PRINTVL DT_SELECT("db", "SUBSTRING(Name, 20, 1) IS NULL")
PRINTVL DT_SELECT("db", "LEN(SUBSTRING('😀', 1, 1)) = 1")
PRINTVL DT_SELECT("db", "SUBSTRING('😀', 1, 1) = SUBSTRING('😀', 2, 1)")
PRINTVL DT_SELECT("db", "LEN(TRIM('　x　')) = 1")
RESULT = DT_CREATE("numbers")
RESULT = DT_COLUMN_ADD("numbers", "v", "int64")
RESULT = DT_ROW_ADD("numbers", "v", 3)
PRINTVL DT_SELECT("numbers", "v / 2 > 1")
PRINTVL DT_SELECT("numbers", "v = '3'")
PRINTVL DT_SELECT("numbers", "v IN ('3')")
PRINTVL DT_SELECT("numbers", "CONVERT(' 3 ', 'System.Int64') = 3")
PRINTVL DT_SELECT("numbers", "CONVERT(CONVERT('2.5', 'System.Decimal'), 'System.Int64') = 2")
PRINTVL DT_SELECT("numbers", "CONVERT(CONVERT('9007199254740993', 'System.Decimal'), 'System.Int64') = 9007199254740993")
RESULT = DT_CELL_SET("db", 0, "Name", " 12 ")
PRINTVL DT_CELL_GET("db", 0, "Name")`);
  assert.equal(queries.event.type, "halt", JSON.stringify(queries));
  assert.equal(queries.output, "1\n2\n2\n0\n2\n1\n1\n1\n1\n1\n1\n12\n");
  const nullComposition = await run(`RESULT = DT_CREATE("nullable")
RESULT = DT_COLUMN_ADD("nullable", "value", "int64")
RESULT = DT_ROW_ADD("nullable", "value", 0)
RESULT = DT_ROW_ADD("nullable", "value", 1)
RESULT = DT_ROW_ADD("nullable")
PRINTVL DT_SELECT("nullable", "value = NULL OR value = 1")
PRINTVL DT_SELECT("nullable", "value = 1 OR value = NULL")
PRINTVL DT_SELECT("nullable", "NOT (value = NULL OR value = 1)")
PRINTVL DT_SELECT("nullable", "NOT (value = NULL AND value = 1)")
PRINTVL DT_SELECT("nullable", "NOT (value = 1 AND value = NULL)")
PRINTVL DT_SELECT("nullable", "NOT (value = 0 AND value = NULL)")
PRINTVL DT_SELECT("nullable", "NOT (value = NULL)")`);
  assert.equal(nullComposition.event.type, "halt", JSON.stringify(nullComposition));
  assert.equal(nullComposition.output, "1\n1\n1\n0\n1\n1\n0\n");
  const datetimeSetup = `#DIMS SCHEMA, 2
#DIMS DATA
SCHEMA = "<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema' xmlns:msdata='urn:schemas-microsoft-com:xml-msdata'><xs:element name='set' msdata:MainDataTable='db'><xs:complexType><xs:choice><xs:element name='db'><xs:complexType><xs:sequence><xs:element name='id' type='xs:long'/><xs:element name='when' type='xs:dateTime' msdata:DateTimeMode='Unspecified'/></xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType><xs:unique name='id' msdata:PrimaryKey='true'><xs:selector xpath='.//db'/><xs:field xpath='id'/></xs:unique></xs:element></xs:schema>"
DATA = "<DocumentElement><db><id>1</id><when>2024-03-01T00:00:00</when></db></DocumentElement>"
PRINTVL DT_FROMXML("db", SCHEMA, DATA)`;
  const datetime = await run(`${datetimeSetup}
PRINTSL DT_CELL_GETS("db", 0, "when")
PRINTVL DT_SELECT("db", "CONVERT(when, 'System.String') = '03/01/2024 00:00:00'")`);
  assert.equal(datetime.event.type, "halt", JSON.stringify(datetime));
  assert.equal(datetime.output, "1\n03/01/2024 00:00:00\n1\n");
  const datetimeWrite = await run(`${datetimeSetup}
PRINTVL DT_ROW_SET("db", 1, "when", "2024-03-02")`);
  assert.equal(datetimeWrite.event.type, "fault", JSON.stringify(datetimeWrite));
  assert.equal(datetimeWrite.event.fault.code, "E_DT_VALUE_TYPE");
  assert.equal(datetimeWrite.output, "1\n");
  const numericSuccessCases = numericCases.filter(({ expected }) => expected !== undefined);
  const numericBody = numericSuccessCases
    .map(({ values, filter }) => [
      'RESULT = DT_RELEASE("numeric")',
      'RESULT = DT_CREATE("numeric")',
      'RESULT = DT_COLUMN_ADD("numeric", "value", "int64")',
      ...values.map(value => `RESULT = DT_ROW_ADD("numeric", "value", ${value})`),
      `PRINTVL DT_SELECT("numeric", ${JSON.stringify(filter)})`,
    ].join("\n"))
    .join("\n");
  const numeric = await run(numericBody);
  assert.equal(numeric.event.type, "halt", JSON.stringify(numeric));
  assert.equal(numeric.output, numericSuccessCases.map(({ expected }) => `${expected}\n`).join(""));
  for (const numericError of numericCases.filter(({ error }) => error !== undefined)) {
    const errorBody = [
      'RESULT = DT_CREATE("numeric")',
      'RESULT = DT_COLUMN_ADD("numeric", "value", "int64")',
      ...numericError.values.map(value => `RESULT = DT_ROW_ADD("numeric", "value", ${value})`),
      `PRINTVL DT_SELECT("numeric", ${JSON.stringify(numericError.filter)})`,
    ].join("\n");
    const numericFault = await run(errorBody);
    assert.equal(numericFault.event.type, "fault", JSON.stringify(numericFault));
    assert.equal(numericFault.event.fault.code, "E_DT_FILTER", JSON.stringify(numericFault));
  }
  const cdata = await run(`#DIMS SCHEMA, 2
#DIMS DATA
RESULT = DT_CREATE("cdata")
RESULT = DT_COLUMN_ADD("cdata", "s")
DATA '= DT_TOXML("cdata", SCHEMA)
RESULT = DT_RELEASE("cdata")
PRINTVL DT_FROMXML("cdata", SCHEMA:0, "<DocumentElement><cdata><id>1</id><s>before<![CDATA[a<b & c]]>&amp;after</s></cdata></DocumentElement>")
PRINTSL DT_CELL_GETS("cdata", 0, "s")`);
  assert.equal(cdata.event.type, "halt", JSON.stringify(cdata));
  assert.equal(cdata.output, "1\nbeforea<b & c&after\n");
  const xml = await run(`#DIMS DATA
PRINTVL XML_DOCUMENT(0, "<xml/>")
PRINTSL XML_TOSTR(0)
PRINTVL XML_DOCUMENT(1, "<xml></xml>")
PRINTSL XML_TOSTR(1)
DATA = "<root><a><![CDATA[a<b]]></a><b>old</b></root>"
PRINTVL XML_SET(DATA, "/root[a='a<b']/b", "new", 0, 1)
PRINTSL DATA
PRINTVL XML_SET(DATA, "/root/a/text()", "x>y", 0, 0)
PRINTSL DATA
PRINTVL XML_SET(DATA, "/root/a", "plain", 0, 1)
PRINTSL DATA`);
  assert.equal(xml.event.type, "halt", JSON.stringify(xml));
  assert.equal(xml.output, "1\n<xml />\n1\n<xml></xml>\n1\n<root><a><![CDATA[a<b]]></a><b>new</b></root>\n1\n<root><a><![CDATA[x>y]]></a><b>new</b></root>\n1\n<root><a>plain</a><b>new</b></root>\n");
  const html = await run('HTML_PRINT "<button value=\'1\' title=\'A > B\'>X</button>"');
  assert.equal(html.event.type, "halt", JSON.stringify(html));
  assert.equal(html.output.trimEnd(), "X");
  const cdataNodes = await run(`PRINTVL XML_GET("<r>a&amp;b<![CDATA[x<y]]><![CDATA[z]]>end</r>", "/r/text()", 1, 3)
PRINTSL RESULTS:0
PRINTSL RESULTS:1
PRINTSL RESULTS:2
PRINTSL RESULTS:3
PRINTVL XML_GET("<r><![CDATA[x<y]]></r>", "/r/text()", 1, 2)
PRINTFORML [%RESULTS:0%]`);
  assert.equal(cdataNodes.event.type, "halt", JSON.stringify(cdataNodes));
  assert.equal(cdataNodes.output, "1\na&amp;b\n\n\n\n1\n[]\n");
  const language = await run(`RESULT = XML_DOCUMENT("labels", "<r xml:lang='en-US'><label>Start</label><label xml:lang='ko'>시작</label></r>")
PRINTVL XML_GET_BYNAME("labels", "//label[lang('EN')]", 1, 1)
PRINTSL RESULTS:0`);
  assert.equal(language.event.type, "halt", JSON.stringify(language));
  assert.equal(language.output, "1\nStart\n");
  console.log("DataTable compatibility and snapshot browser ok");
} finally {
  await browser.close();
}
