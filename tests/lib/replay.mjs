import assert from "node:assert/strict";

export async function assertReplayImport(page, expected = "Replay completed without divergence.", timeout) {
  await page.locator("#editor-replay-import:enabled").waitFor({ timeout });
  const status = await page.locator("#editor-replay-status").textContent();
  if (expected instanceof RegExp) assert.match(status, expected);
  else assert.equal(status, expected);
}
