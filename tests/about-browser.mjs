import assert from "node:assert/strict";
import { readFile, mkdir } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const manifest = await readFile("Cargo.toml", "utf8");
const metadata = manifest.match(/\[workspace\.package\]([\s\S]*?)(?=\n\[|$)/u)?.[1];
assert.ok(metadata);
const version = metadata.match(/^version\s*=\s*"([^"]+)"/mu)?.[1];
const license = metadata.match(/^license\s*=\s*"([^"]+)"/mu)?.[1];
assert.ok(version && license);
const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.context().setOffline(true);
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.locator("#open-settings").click();
  const about = page.locator(".settings-about");
  assert.equal(await about.locator("h3").textContent(), "About Brera");
  assert.deepEqual(await about.locator("dd").allTextContents(), [version, license]);
  assert.equal(await about.locator("a").count(), 0, "About must not include repository links");
  const details = about.locator("details");
  assert.equal(await details.count(), 3);
  await details.first().locator("summary").focus();
  await page.keyboard.press("Enter");
  assert.notEqual(await details.first().getAttribute("open"), null);
  await page.keyboard.press("Enter");
  assert.equal(await details.first().getAttribute("open"), null);
  for (const [index, path] of ["LICENSE", "runtime/fonts/OFL-1.1.txt", "runtime/THIRD_PARTY_NOTICES"].entries()) {
    const detail = details.nth(index);
    assert.equal(await detail.getAttribute("open"), null);
    await detail.locator("summary").click();
    assert.equal(await detail.locator("pre").isVisible(), true);
    assert.equal((await detail.locator("pre").textContent()).trim(), (await readFile(path, "utf8")).trim());
    await detail.locator("summary").click();
  }
  await mkdir("build", { recursive: true });
  await about.scrollIntoViewIfNeeded();
  await page.screenshot({ path: "build/about-settings.png" });
  await page.setViewportSize({ width: 360, height: 640 });
  await details.first().locator("summary").click();
  const layout = await about.evaluate(element => {
    const panel = document.querySelector("#settings-panel");
    const rect = panel.getBoundingClientRect();
    const pre = element.querySelector("pre");
    return { overflow: element.scrollWidth - element.clientWidth, licenseOverflow: pre.scrollWidth - pre.clientWidth, left: rect.left, right: rect.right, width: innerWidth };
  });
  assert.ok(layout.overflow <= 1 && layout.licenseOverflow <= 1, JSON.stringify(layout));
  assert.ok(layout.left >= 0 && layout.right <= layout.width, JSON.stringify(layout));
  await page.screenshot({ path: "build/about-settings-narrow.png" });
  await page.locator("#open-settings").click();
  assert.equal(await page.locator("#settings-panel").isHidden(), true);
} finally {
  await browser.close();
}
console.log("about browser ok");
