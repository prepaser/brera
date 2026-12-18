import { existsSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { chromium } from "playwright";
import { useWorkspaceTemp } from "./workspace-temp.mjs";

function managedChromiumExecutable() {
  const expected = chromium.executablePath();
  if (existsSync(expected)) return expected;
  const revision = basename(dirname(dirname(expected)));
  const workspaceCopy = join(
    fileURLToPath(new URL("../../build/browsers/", import.meta.url)),
    revision,
    "chrome-linux64",
    "chrome",
  );
  if (process.platform === "linux" && !process.env.PLAYWRIGHT_BROWSERS_PATH && existsSync(workspaceCopy)) return workspaceCopy;
  throw new Error(
    `Playwright Chromium is missing at ${expected}; run npx playwright install chromium ` +
      "or set BRERA_CHROMIUM_EXECUTABLE, or use BRERA_SYSTEM_CHROMIUM=1",
  );
}

export function chromiumExecutable({ system = false } = {}) {
  const configured = process.env.BRERA_CHROMIUM_EXECUTABLE;
  if (configured) return configured;
  if (!system && process.env.BRERA_SYSTEM_CHROMIUM !== "1") {
    const managed = managedChromiumExecutable();
    if (managed) return managed;
  }
  if (!existsSync("/usr/bin/chromium")) {
    throw new Error("System Chromium is missing; set BRERA_CHROMIUM_EXECUTABLE to its path");
  }
  return "/usr/bin/chromium";
}

export async function launchChromium(options = {}) {
  await useWorkspaceTemp();
  const { args: optionArgs = [], executablePath, ...launchOptions } = options;
  const args = [
    "--disable-dev-shm-usage",
    "--renderer-process-limit=2",
    ...optionArgs,
  ];
  return chromium.launch({
    headless: true,
    ...launchOptions,
    env: { ...process.env, ...launchOptions.env },
    args,
    executablePath: executablePath ?? chromiumExecutable(),
  });
}
