import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: 'export {HtmlLayoutService} from "./web/runtime/html-layout.ts"; export {ConsoleModel,ConsoleRenderer} from "./web/runtime/console-model.ts"; export {createConsoleLayoutMeasure} from "./web/runtime/console-layout.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "BreraHtmlLayoutTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(
    "<!doctype html><div id='console' style='font:16px monospace;width:80px'></div>",
  );
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(async () => {
    const consoleElement = document.querySelector("#console");
    const service = new BreraHtmlLayoutTest.HtmlLayoutService(consoleElement, async (name) =>
      ["face", "fa ce", "fa'ce", "fa&ce"].includes(name) ? { width: 40, height: 20 } : null,
    );
    const pixels = (await service.layout("AB", "length", 1)).integer;
    const firstLinePixels = (
      await service.layout("A<br><b>LONG SECOND LINE</b>", "length", 1)
    ).integer;
    const singleCharacterPixels = (await service.layout("A", "length", 1)).integer;
    const ignoredLaterImagePixels = (
      await service.layout("A<br><img src='missing'>", "length", 1)
    ).integer;
    const ignoredLaterImageSubstring = (
      await service.layout("A<br><img src='missing'>", "substring", 20)
    ).strings;
    const columns = (await service.layout("AB", "length", 0)).integer;
    const split = (await service.layout("<b>ABCD</b>", "substring", 3)).strings;
    const lines = (await service.layout("<b>ABCD</b>", "lines", 3)).integer;
    const wideLines = (await service.layout("A".repeat(200), "lines", 80)).integer;
    const breakSplit = (await service.layout("AB<br>CD", "substring", 20)).strings;
    const selfClosingBreakSplit = (
      await service.layout("AB<br/>CD", "substring", 20)
    ).strings;
    const spacedSelfClosingBreakSplit = (
      await service.layout("AB<br />CD", "substring", 20)
    ).strings;
    const selfClosingBreakLines = (
      await service.layout("AB<br/>CD", "lines", 20)
    ).integer;
    const escapedLessThanSplit = (
      await service.layout("A&lt;B", "substring", 20)
    ).strings;
    const escapedAmpersandLines = (
      await service.layout("A&amp;B", "lines", 20)
    ).integer;
    const commentSubstring = (
      await service.layout("<!--note-->A", "substring", 20)
    ).strings;
    const commentLines = (
      await service.layout("A<!--note-->B", "lines", 20)
    ).integer;
    const wideGlyphSubstring = (
      await service.layout("漢", "substring", 1)
    ).strings;
    const wideGlyphLines = (
      await service.layout("漢", "lines", 1)
    ).integer;
    const quotedAttributeSplit = (
      await service.layout('<font face="a>b">ABCD</font>', "substring", 3)
    ).strings;
    const quotedAttributeLines = (
      await service.layout('<font face="a>b">ABCD</font>', "lines", 3)
    ).integer;
    const tabAttributeSplit = (
      await service.layout("<font\tface='serif'>ABCD</font>", "substring", 3)
    ).strings;
    const newlineAttributeSplit = (
      await service.layout("<font\nface='serif'>ABCD</font>", "substring", 3)
    ).strings;
    const fontMetricSplit = (
      await service.layout('<font face="serif">WW</font>', "substring", 3)
    ).strings;
    const kerningHtml = '<font face="serif">AVAVAV</font>';
    const kerningPixels = (await service.layout(kerningHtml, "length", 1)).integer;
    const kerningSplit = (
      await service.layout(kerningHtml, "substring", Math.ceil(kerningPixels / 8))
    ).strings;
    const imagePixels = (await service.layout("<img src='face' height='100'>", "length", 1))
      .integer;
    const paddedImagePixels = (
      await service.layout("<img src='face' width=' 10 ' height='100'>", "length", 1)
    ).integer;
    const zeroImagePixels = (
      await service.layout("<img src='face' width='0' height='0'>", "length", 1)
    ).integer;
    const shapePixels = (
      await service.layout("<nobr><shape type='rect' param='0,0,200px,100'></nobr>", "length", 1)
    ).integer;
    const spacePixels = (
      await service.layout("A<shape type='space' param='100'>B", "length", 1)
    ).integer;
    const invalidShapePixels = (
      await service.layout("<shape type='foo' param='1'>", "length", 1)
    ).integer;
    const namedShapePixels = (
      await service.layout("<nobr><shape type='foo' param='1' color='red'></nobr>", "length", 1)
    ).integer;
    const namedShapeLiteralPixels = (
      await service.layout(
        "<nobr>&lt;shape type='foo' param='1' color='#FF0000'&gt;</nobr>",
        "length",
        1,
      )
    ).integer;
    const focusShapePixels = (
      await service.layout(
        "<nobr><shape type='foo' param='1' color='red' bcolor='DarkSeaGreen'></nobr>",
        "length",
        1,
        0x8fbc8b,
      )
    ).integer;
    const focusShapeLiteralPixels = (
      await service.layout(
        "<nobr>&lt;shape type='foo' param='1' color='#FF0000'&gt;</nobr>",
        "length",
        1,
      )
    ).integer;
    const invalidShapeLiteralPixels = (
      await service.layout("&lt;shape type='foo' param='1'&gt;", "length", 1)
    ).integer;
    const zeroRectPixels = (
      await service.layout("<shape type='rect' param='0'>", "length", 1)
    ).integer;
    const zeroRectLiteralPixels = (
      await service.layout("&lt;shape type='rect' param='0'&gt;", "length", 1)
    ).integer;
    const negativeSpacePixels = (
      await service.layout("<nobr>A<shape type='space' param='-50'>B</nobr>", "length", 1)
    ).integer;
    const positionedButtonPixels = (
      await service.layout("<nobr><button value='1' pos='100'>x</button></nobr>", "length", 1)
    ).integer;
    const plainButtonPixels = (
      await service.layout("<nobr><button value='1'>x</button></nobr>", "length", 1)
    ).integer;
    const positionedNonbuttonPixels = (
      await service.layout("<nobr><nonbutton pos='100'>x</nonbutton></nobr>", "length", 1)
    ).integer;
    const leadingPositionedPixels = (
      await service.layout("<nobr>A<b><button value='1' pos='100'>x</button></b></nobr>", "length", 1)
    ).integer;
    const negativePositionedPixels = (
      await service.layout("<nobr>A<button value='1' pos='-100'>x</button></nobr>", "length", 1)
    ).integer;
    const plainLeadingPixels = (await service.layout("<nobr>Ax</nobr>", "length", 1)).integer;
    const nestedPositionedSubstring = (
      await service.layout(
        "<nobr><button value='1' pos='100'><b>x</b>y</button></nobr>",
        "substring",
        5,
      )
    ).strings;
    const positionedSubstring = (
      await service.layout("<nobr><button value='1' pos='100'>x</button>Y</nobr>", "substring", 3)
    ).strings;
    const imageSplit = (
      await service.layout("<img src='face' height='100'>X", "substring", 4)
    ).strings;
    const imageLines = (
      await service.layout("<img src='face' height='100'>X", "lines", 4)
    ).integer;
    const oversizedImageMarkup = "<img src='face'><img src='face'>";
    const oversizedImageSubstring = (
      await service.layout(oversizedImageMarkup, "substring", 1)
    ).strings;
    const oversizedImageLines = (
      await service.layout(oversizedImageMarkup, "lines", 1)
    ).integer;
    const styledOversizedImage = "<b><img src='face'></b>";
    const styledOversizedImageLines = (await service.layout(styledOversizedImage, "lines", 1)).integer;
    const styledOversizedImageSubstring = (await service.layout(styledOversizedImage, "substring", 1)).strings;
    const textImageSplit = (
      await service.layout("A<img src='face'>", "substring", 1)
    ).strings;
    const textStyledSplit = (
      await service.layout("A<b>B</b>", "substring", 1)
    ).strings;
    const escapedImageMarkup = "<img src='fa\\'ce'>";
    const escapedImagePixels = (
      await service.layout(escapedImageMarkup, "length", 1)
    ).integer;
    const escapedImageSubstring = (
      await service.layout(escapedImageMarkup, "substring", 20)
    ).strings;
    const escapedSpaceMarkup = "<img src='fa\\sce'>";
    const escapedSpacePixels = (
      await service.layout(escapedSpaceMarkup, "length", 1)
    ).integer;
    const escapedEntityMarkup = "<img src='fa\\&amp;ce'>";
    const escapedEntityPixels = (
      await service.layout(escapedEntityMarkup, "length", 1)
    ).integer;
    const missingImagePixels = (
      await service.layout("<img src='missing'>", "length", 1)
    ).integer;
    const missingImageSubstring = (
      await service.layout("<img src='missing'>", "substring", 20)
    ).strings;
    const missingMarkup = "<img src='missing' srcb='hover' srcm='map' height='125' width='-50px' ypos='10'>";
    const missingAltText = "<img src='missing' srcb='hover' srcm='map' height='125' width='-50px' ypos='10'>";
    const canonicalMissingPixels = (
      await service.layout(`<nobr>${missingMarkup}</nobr>`, "length", 1)
    ).integer;
    const serifMissingPixels = (
      await service.layout(`<nobr><font face='serif'>${missingMarkup}</font></nobr>`, "length", 1)
    ).integer;
    const literalMissingPixels = (
      await service.layout(
        `<nobr>${missingAltText.replaceAll("<", "&lt;").replaceAll(">", "&gt;")}</nobr>`,
        "length",
        1,
      )
    ).integer;
    const noResolverService = new BreraHtmlLayoutTest.HtmlLayoutService(consoleElement);
    const noResolverPixels = (
      await noResolverService.layout(`<nobr>${missingMarkup}</nobr>`, "length", 1)
    ).integer;
    noResolverService.dispose();
    const nonLifoSplit = [];
    let nonLifoRest = "<b><i>ABCDEFGH</b>IJKL</i>";
    while (nonLifoRest) {
      const [head, tail] = (await service.layout(nonLifoRest, "substring", 3)).strings;
      nonLifoSplit.push(head);
      nonLifoRest = tail;
    }
    let imageError = "";
    let widthError = "";
    let escapedLessThanLinesError = "";
    const rejectMalformedHtml = async (html) => {
      const errors = [];
      for (const [operation, argument] of [["length", 1], ["lines", 20], ["substring", 20]]) {
        try {
          await service.layout(html, operation, argument);
        } catch (error) {
          errors.push(String(error));
        }
      }
      return errors;
    };
    const malformedNumericErrors = await rejectMalformedHtml(
      "<img src='missing' height='10foo'>",
    );
    const malformedPixelNumericErrors = await rejectMalformedHtml(
      "<img src='missing' width='10pxfoo'>",
    );
    const outOfRangeNumericErrors = await rejectMalformedHtml(
      "<img src='face' height='2147483648'>",
    );
    const unknownTagErrors = await rejectMalformedHtml("<unknown>x</unknown>");
    const invalidEntityErrors = await rejectMalformedHtml("A&bad;");
    const outOfRangeEntityErrors = await rejectMalformedHtml("A&#x10000;");
    try {
      await service.layout("<img src='missing'>", "length", 0);
    } catch (error) {
      imageError = String(error);
    }
    try {
      await service.layout("AB", "lines", 0);
    } catch (error) {
      widthError = String(error);
    }
    try {
      await service.layout("A&lt;B", "lines", 20);
    } catch (error) {
      escapedLessThanLinesError = String(error);
    }
    service.dispose();
    return {
      pixels,
      firstLinePixels,
      singleCharacterPixels,
      ignoredLaterImagePixels,
      ignoredLaterImageSubstring,
      columns,
      expectedColumns: Math.ceil((2 * pixels) / 16),
      split,
      lines,
      wideLines,
      breakSplit,
      selfClosingBreakSplit,
      spacedSelfClosingBreakSplit,
      selfClosingBreakLines,
      escapedLessThanSplit,
      escapedAmpersandLines,
      escapedLessThanLinesError,
      commentSubstring,
      commentLines,
      wideGlyphSubstring,
      wideGlyphLines,
      quotedAttributeSplit,
      quotedAttributeLines,
      tabAttributeSplit,
      newlineAttributeSplit,
      fontMetricSplit,
      kerningHtml,
      kerningSplit,
      imagePixels,
      paddedImagePixels,
      zeroImagePixels,
      shapePixels,
      spacePixels,
      invalidShapePixels,
      invalidShapeLiteralPixels,
      namedShapePixels,
      namedShapeLiteralPixels,
      focusShapePixels,
      focusShapeLiteralPixels,
      zeroRectPixels,
      zeroRectLiteralPixels,
      negativeSpacePixels,
      positionedButtonPixels,
      plainButtonPixels,
      positionedNonbuttonPixels,
      leadingPositionedPixels,
      negativePositionedPixels,
      plainLeadingPixels,
      nestedPositionedSubstring,
      positionedSubstring,
      imageSplit,
      imageLines,
      oversizedImageSubstring,
      oversizedImageLines,
      styledOversizedImageLines,
      styledOversizedImageSubstring,
      textImageSplit,
      textStyledSplit,
      escapedImagePixels,
      escapedImageSubstring,
      escapedSpacePixels,
      escapedEntityPixels,
      missingImagePixels,
      missingImageSubstring,
      canonicalMissingPixels,
      serifMissingPixels,
      literalMissingPixels,
      noResolverPixels,
      nonLifoSplit,
      imageError,
      widthError,
      malformedNumericErrors,
      malformedPixelNumericErrors,
      outOfRangeNumericErrors,
      unknownTagErrors,
      invalidEntityErrors,
      outOfRangeEntityErrors,
      probes: document.querySelectorAll(".brera-html-layout-probe").length,
    };
  });
  assert.equal(result.columns, result.expectedColumns);
  assert.ok(result.pixels > 0);
  assert.equal(result.firstLinePixels, result.singleCharacterPixels);
  assert.equal(result.ignoredLaterImagePixels, result.singleCharacterPixels);
  assert.deepEqual(result.ignoredLaterImageSubstring, ["A", "<img src='missing'>"]);
  assert.deepEqual(result.split, ["<b>AB</b>", "<b>CD</b>"]);
  assert.equal(result.lines, 2);
  assert.ok(result.wideLines > 1);
  assert.deepEqual(result.breakSplit, ["AB", "CD"]);
  assert.deepEqual(result.selfClosingBreakSplit, ["AB", "CD"]);
  assert.deepEqual(result.spacedSelfClosingBreakSplit, ["AB", "CD"]);
  assert.equal(result.selfClosingBreakLines, 2);
  assert.deepEqual(result.escapedLessThanSplit, ["A", "<B"]);
  assert.equal(result.escapedAmpersandLines, 1);
  assert.match(result.escapedLessThanLinesError, /did not consume input/);
  assert.deepEqual(result.commentSubstring, ["<!--note-->A", ""]);
  assert.equal(result.commentLines, 1);
  assert.deepEqual(result.wideGlyphSubstring, ["漢", ""]);
  assert.equal(result.wideGlyphLines, 1);
  assert.deepEqual(result.quotedAttributeSplit, [
    '<font face="a>b">AB</font>',
    '<font face="a>b">CD</font>',
  ]);
  assert.equal(result.quotedAttributeLines, 2);
  assert.deepEqual(result.tabAttributeSplit, [
    "<font\tface='serif'>AB</font>",
    "<font\tface='serif'>CD</font>",
  ]);
  assert.deepEqual(result.newlineAttributeSplit, [
    "<font\nface='serif'>AB</font>",
    "<font\nface='serif'>CD</font>",
  ]);
  assert.deepEqual(result.fontMetricSplit, [
    '<font face="serif">W</font>',
    '<font face="serif">W</font>',
  ]);
  assert.deepEqual(result.kerningSplit, [result.kerningHtml, ""]);
  assert.equal(result.imagePixels, 32);
  assert.ok(result.paddedImagePixels > 0);
  assert.equal(result.zeroImagePixels, 32);
  assert.equal(result.shapePixels, 200);
  assert.ok(result.spacePixels > result.pixels);
  assert.equal(result.invalidShapePixels, result.invalidShapeLiteralPixels);
  assert.equal(result.namedShapePixels, result.namedShapeLiteralPixels);
  assert.equal(result.focusShapePixels, result.focusShapeLiteralPixels);
  assert.equal(result.zeroRectPixels, result.zeroRectLiteralPixels);
  assert.ok(result.negativeSpacePixels < result.pixels);
  assert.equal(result.positionedButtonPixels, result.plainButtonPixels);
  assert.equal(result.positionedNonbuttonPixels, result.positionedButtonPixels);
  assert.equal(result.leadingPositionedPixels, result.plainLeadingPixels);
  assert.equal(result.negativePositionedPixels, result.plainLeadingPixels);
  assert.deepEqual(result.nestedPositionedSubstring, [
    "<nobr><button value='1' pos='100'><b>x</b>y</button></nobr>",
    "",
  ]);
  assert.deepEqual(result.positionedSubstring, [
    "<nobr><button value='1' pos='100'>x</button>Y</nobr>",
    "",
  ]);
  assert.deepEqual(result.imageSplit, ["<img src='face' height='100'>", "X"]);
  assert.equal(result.imageLines, 2);
  assert.deepEqual(result.oversizedImageSubstring, [
    "<img src='face'>",
    "<img src='face'>",
  ]);
  assert.equal(result.oversizedImageLines, 2);
  assert.equal(result.styledOversizedImageLines, 1);
  assert.deepEqual(result.styledOversizedImageSubstring, ["<b><img src='face'></b>", ""]);
  assert.deepEqual(result.textImageSplit, ["A", "<img src='face'>"]);
  assert.deepEqual(result.textStyledSplit, ["A<b></b>", "<b>B</b>"]);
  assert.equal(result.escapedImagePixels, result.imagePixels);
  assert.deepEqual(result.escapedImageSubstring, ["<img src='fa\\'ce'>", ""]);
  assert.equal(result.escapedSpacePixels, result.imagePixels);
  assert.equal(result.escapedEntityPixels, result.imagePixels);
  assert.ok(result.missingImagePixels > 0);
  assert.deepEqual(result.missingImageSubstring, ["<img src='missing'>", ""]);
  assert.equal(result.canonicalMissingPixels, result.literalMissingPixels);
  assert.equal(result.serifMissingPixels, result.canonicalMissingPixels);
  assert.equal(result.noResolverPixels, result.canonicalMissingPixels);
  assert.deepEqual(result.nonLifoSplit, [
    "<b><i>AB</i></b>",
    "<b><i>CD</i></b>",
    "<b><i>EF</i></b>",
    "<b><i>GH</b></i>",
    "<i>IJ</i>",
    "<i>KL</i>",
  ]);
  assert.equal(result.imageError, "");
  assert.match(result.widthError, /width must be positive/);
  assert.equal(result.malformedNumericErrors.length, 3);
  assert.ok(result.malformedNumericErrors.every((error) => /not numeric/.test(error)));
  assert.equal(result.malformedPixelNumericErrors.length, 3);
  assert.ok(result.malformedPixelNumericErrors.every((error) => /not numeric/.test(error)));
  assert.equal(result.outOfRangeNumericErrors.length, 3);
  assert.ok(result.outOfRangeNumericErrors.every((error) => /not numeric/.test(error)));
  assert.equal(result.unknownTagErrors.length, 3);
  assert.ok(result.unknownTagErrors.every((error) => /Unsupported HTML tag/.test(error)));
  assert.equal(result.invalidEntityErrors.length, 3);
  assert.ok(result.invalidEntityErrors.every((error) => /Invalid HTML character reference/.test(error)));
  assert.equal(result.outOfRangeEntityErrors.length, 3);
  assert.ok(result.outOfRangeEntityErrors.every((error) => /out of range/.test(error)));
  assert.equal(result.probes, 0);

  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ content: bundle });
  await page.evaluate(async () => {
    await document.fonts.load('18px "Brera Era Mono"');
    const element = document.createElement("section");
    element.className = "console emuera-sized";
    element.style.cssText = 'position:fixed;left:0;top:0;width:1400px;height:240px;--emuera-font-size:18px;--emuera-line-height:20px;--emuera-font-family:"Brera Era Mono"';
    document.body.append(element);
    const service = new BreraHtmlLayoutTest.HtmlLayoutService(element);
    const measure = BreraHtmlLayoutTest.createConsoleLayoutMeasure(element);
    const renderer = new BreraHtmlLayoutTest.ConsoleRenderer(element);
    renderer.setWrapOptions({ columns: 155, buttonWrap: false, compatiLinefeedAs1739: false, measure });
    const headings = [
      [
        { op: "text", text: "=========== ＡＢ ==" },
        { op: "button", label: "【★】", value: { type: "int", value: 1 } },
        { op: "button", label: "[ＡＢＣ]", value: { type: "int", value: 2 } },
        { op: "plainText", text: "=" },
        { op: "button", label: "[ＤＥ]", value: { type: "int", value: 3 } },
        { op: "plainText", text: "=" },
        { op: "button", label: "[ＦＧ]", value: { type: "int", value: 4 } },
        { op: "plainText", text: "=" },
      ],
      [
        { op: "button", label: "▼[－][ＨＩＪＫ]", value: { type: "int", value: 5 } },
        { op: "plainText", text: " == " },
        { op: "button", label: "[CONFIG]", value: { type: "int", value: 6 } },
        { op: "plainText", text: "=" },
      ],
    ];
    const check = async (font, ops, padding) => {
      measure.refresh();
      const model = new BreraHtmlLayoutTest.ConsoleModel();
      model.apply([{ op: "font", name: font }, ...ops]);
      renderer.render(model.lines);
      const range = document.createRange();
      range.selectNodeContents(element.firstElementChild);
      const pixels = Math.ceil(range.getBoundingClientRect().width);
      const html = model.popPrintingHtml();
      const measured = (await service.layout(html, "length", 1)).integer;
      if (pixels !== measured) throw new Error(`${font}: rendered ${pixels}px, measured ${measured}px`);
      if (padding) {
        const columns = (await service.layout(html, "length", 0)).integer;
        model.apply([{ op: "font", name: font }, ...ops,
          { op: "text", text: "=".repeat(Math.max(155 - columns, 0)) }, { op: "newline" }]);
        renderer.render(model.lines);
        if (element.children.length !== 1) throw new Error(`${font}: separator wrapped`);
        range.selectNodeContents(element.firstElementChild);
        if (range.getBoundingClientRect().width > element.clientWidth) throw new Error(`${font}: separator overflowed`);
      }
    };
    try {
      for (const ops of headings) {
        await check("굴림체", ops, true);
        await check('Missing, "Font"', ops, true);
        await check("serif", ops, false);
        element.style.setProperty("--brera-font-override", '"Brera Era Mono"');
        await check("serif", ops, false);
        element.style.setProperty("--brera-font-force", '"Brera Era Mono"');
        await check("serif", ops, true);
        element.style.removeProperty("--brera-font-force");
        element.style.removeProperty("--brera-font-override");
        await check("serif", ops, false);
      }
    } finally {
      service.dispose();
      measure.dispose();
      element.remove();
    }
  });
  const cancelled = await page.evaluate(async () => {
    let releaseImage;
    const service = new BreraHtmlLayoutTest.HtmlLayoutService(
      document.querySelector("#console"),
      () => new Promise((resolve) => { releaseImage = resolve; }),
    );
    const probe = document.querySelector(".brera-html-layout-probe:last-of-type");
    let measurements = 0;
    const replaceChildren = probe.replaceChildren.bind(probe);
    probe.replaceChildren = (...children) => { measurements++; replaceChildren(...children); };
    const controller = new AbortController();
    const result = service.layout("<img src='face'>", "length", 1, undefined, controller.signal)
      .then(() => "complete", (error) => error.name);
    controller.abort();
    const outcome = await result;
    service.dispose();
    releaseImage({ width: 40, height: 20 });
    await new Promise((resolve) => setTimeout(resolve, 0));
    return { outcome, measurements, attached: probe.isConnected };
  });
  assert.deepEqual(cancelled, { outcome: "AbortError", measurements: 0, attached: false });
} finally {
  await browser.close();
}

console.log("HTML layout browser ok");
