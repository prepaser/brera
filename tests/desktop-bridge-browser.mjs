import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";

import { launchChromium } from "./lib/browser.mjs";
import { goTestEnvironment, makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const exec = promisify(execFile);
const dir = await makeWorkspaceTemp("brera-desktop-bridge-");
const html = join(dir, "brera.html");
const goEnv = await goTestEnvironment(dir, { BRERA_SKIP_BUILD: "0" });
const browser = await launchChromium();
let allowSlowProject;
const slowProjectAllowed = new Promise((resolve) => {
  allowSlowProject = resolve;
});
let signalSlowProject;
const slowProjectStarted = new Promise((resolve) => {
  signalSlowProject = resolve;
});
let allowSlowProbe;
const slowProbeAllowed = new Promise((resolve) => {
  allowSlowProbe = resolve;
});
let signalSlowProbe;
const slowProbeStarted = new Promise((resolve) => {
  signalSlowProbe = resolve;
});
let allowSlowExtension;
const slowExtensionAllowed = new Promise((resolve) => {
  allowSlowExtension = resolve;
});
let signalSlowExtension;
const slowExtensionStarted = new Promise((resolve) => {
  signalSlowExtension = resolve;
});
let allowNextProject;
const nextProjectAllowed = new Promise((resolve) => {
  allowNextProject = resolve;
});
let signalNextProject;
const nextProjectStarted = new Promise((resolve) => {
  signalNextProject = resolve;
});
let allowProjectRaceExtension;
const projectRaceExtensionAllowed = new Promise((resolve) => {
  allowProjectRaceExtension = resolve;
});
let signalProjectRaceExtension;
const projectRaceExtensionStarted = new Promise((resolve) => {
  signalProjectRaceExtension = resolve;
});

try {
  await exec(
    "go",
    ["run", "./cmd/brera-gen", "-src", "runtime", "-out", html],
    { env: goEnv },
  );
  const insecurePage = await browser.newPage();
  const insecureErrors = [];
  insecurePage.on("pageerror", (error) => insecureErrors.push(error));
  await insecurePage.route("http://brera-insecure.invalid/", (route) => route.fulfill({ path: html }));
  await insecurePage.goto("http://brera-insecure.invalid/");
  assert.equal(await insecurePage.evaluate(() => isSecureContext), false);
  assert.match(await insecurePage.locator("#status").textContent(), /Brera requires WebCrypto/);
  assert.equal(await insecurePage.locator("#project-select").isHidden(), true);
  assert.deepEqual(insecureErrors, []);
  await insecurePage.close();
  const page = await browser.newPage();
  await page.addInitScript(() => {
    globalThis.breraDesktopBeginPage = async () => {};
    globalThis.breraDesktopHeartbeat = async () => {};
  });
  const serveFixture = async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    if (request.method() === "PROPFIND") {
      if (path === "/slow-probe/") {
        signalSlowProbe();
        await slowProbeAllowed;
      }
      await route.fulfill({ status: 405, headers: corsHeaders() });
      return;
    }
    if (path === "/slow-project/") {
      signalSlowProject();
      await slowProjectAllowed;
    }
    if (path === "/next-project/") {
      signalNextProject();
      await nextProjectAllowed;
    }
    if (path === "/project-race-extension/extension.json") {
      signalProjectRaceExtension();
      await projectRaceExtensionAllowed;
    }
    const bodies = {
      "/library/": '<a href="Alpha/">Alpha/</a><a href="Group/">Group/</a>',
      "/library/Alpha/": '<a href="emuera.config">emuera.config</a><a href="TEST.ERB">TEST.ERB</a>',
      "/library/Group/": '<a href="Beta/">Beta/</a>',
      "/library/Group/Beta/": '<a href="emuera.config">emuera.config</a><a href="TEST.ERB">TEST.ERB</a>',
      "/chosen-beta/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/chosen-beta/TEST.ERB": "@SYSTEM_TITLE\nPRINTL Library Beta\nINPUT\nRETURN\n",
      "/project-one/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/project-one/TEST.ERB": "@SYSTEM_TITLE\nPRINTL One\nINPUT\nRETURN\n",
      "/project-two/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/project-two/TEST.ERB": "@SYSTEM_TITLE\nPRINTL Two\nINPUT\nRETURN\n",
      "/slow-project/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/slow-project/TEST.ERB": "@SYSTEM_TITLE\nPRINTL Slow\nINPUT\nRETURN\n",
      "/next-project/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/next-project/TEST.ERB": "@SYSTEM_TITLE\nPRINTL Next\nINPUT\nRETURN\n",
      "/slow-probe/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/slow-probe/TEST.ERB": "@SYSTEM_TITLE\nPRINTL Probe\nINPUT\nRETURN\n",
      "/extension/": '<a href="extension.json">extension.json</a>',
      "/extension/extension.json":
        '{"apiVersion":1,"id":"desktop-test","name":"Desktop test","targets":["project"]}',
      "/extension-collection/":
        '<a href="first/">first/</a><a href="second/">second/</a>',
      "/extension-collection/first/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension-collection/first/extension.json":
        '{"apiVersion":1,"id":"a-first","name":"First extension"}',
      "/extension-collection/first/PATCH.ERB":
        'PATCH("One", "First extension")\n@FIRST\nRETURN\n',
      "/extension-collection/second/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension-collection/second/extension.json":
        '{"apiVersion":1,"id":"b-second","name":"Second extension"}',
      "/extension-collection/second/PATCH.ERB":
        'PATCH("First extension", "Collected extension")\n@SECOND\nRETURN\n',
      "/slow-extension/": '<a href="extension.json">extension.json</a>',
      "/slow-extension/extension.json":
        '{"apiVersion":1,"id":"slow-extension","name":"Slow extension"}',
      "/project-race-extension/": '<a href="extension.json">extension.json</a>',
      "/project-race-extension/extension.json":
        '{"apiVersion":1,"id":"project-race-extension","name":"Project race extension"}',
      "/empty/": "",
    };
    const body = bodies[path];
    if (path === "/slow-extension/extension.json") {
      signalSlowExtension();
      await slowExtensionAllowed;
    }
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers: corsHeaders(),
      contentType: path.endsWith("/") ? "text/html" : "text/plain",
      body: body ?? "",
    });
  };
  await page.route("https://desktop-fixture.invalid/**", serveFixture);
  await page.goto(new URL(`file://${html}`).href);
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-one",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Extension one",
      },
      {
        mountId: "project-one",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Project one",
      },
      {
        mountId: "project-two",
        url: "https://desktop-fixture.invalid/project-two/",
        name: "Project two",
      },
      {
        mountId: "project-failed",
        url: "https://desktop-fixture.invalid/empty/",
        name: "Broken project",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "test-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.showDirectoryPicker = async () => {
      throw new Error("File System Access must not be used in desktop mode");
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });

  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: Desktop test");
  assert.equal(await page.locator("#start-project").isDisabled(), true);
  await click(page, "#select-folder");
  await page.waitForFunction(() => !document.querySelector("#start-project").disabled);
  assert.doesNotMatch(await page.locator("#console").textContent(), /One/);
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  await click(page, "#clear-extension");
  assert.deepEqual(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__), [
    ["pick", "extension", "test-nonce"],
    ["pick", "project", "test-nonce"],
  ]);
  await click(page, "#toolbar-select");
  await click(page, "#select-folder");
  await page.waitForFunction(() => !document.querySelector("#start-project").disabled);
  assert.match(await page.locator("#console").textContent(), /One/);
  assert.equal(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__.some((call) => call[0] === "release" && call[1] === "project-one")), false);
  await startProject(page);
  await page.waitForFunction(() => {
    const calls = globalThis.__BRERA_DESKTOP_CALLS__;
    return calls.some((call) => call[0] === "release" && call[1] === "extension-one") &&
      calls.some((call) => call[0] === "release" && call[1] === "project-one");
  }, undefined, { timeout: 60_000 });
  await waitForStatus(page, "Waiting input");
  await click(page, "#toolbar-select");
  await click(page, "#select-folder");
  await startProject(page);
  await page.waitForFunction(() =>
    document.querySelector("#status")?.getAttribute("data-notice")?.startsWith(
      "No ERB or ERH sources found",
    ),
  );
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  assert.equal(await page.locator("#project-select").isVisible(), true);
  await click(page, "#select-folder");
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .filter((call) => call[0] === "pick" && call[1] === "project").length === 4);
  assert.equal(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__.some((call) => call[0] === "release" && call[1] === "project-failed")), false);
  await click(page, "#toolbar-select");
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .some((call) => call[0] === "release" && call[1] === "project-failed"));

  assert.deepEqual(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__), [
    ["pick", "extension", "test-nonce"],
    ["pick", "project", "test-nonce"],
    ["pick", "project", "test-nonce"],
    ["release", "extension-one", "test-nonce"],
    ["release", "project-one", "test-nonce"],
    ["pick", "project", "test-nonce"],
    ["pick", "project", "test-nonce"],
    ["release", "project-failed", "test-nonce"],
  ]);

  const libraryPage = await browser.newPage();
  await libraryPage.route("https://desktop-fixture.invalid/**", serveFixture);
  await libraryPage.addInitScript(() => {
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "library-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopBeginPage = async () => {};
    globalThis.breraDesktopHeartbeat = async () => {};
    globalThis.breraDesktopPickDirectory = async () => ({
      mountId: "library-parent",
      url: "https://desktop-fixture.invalid/library/",
      identity: "desktop-library",
      name: "Games",
    });
    globalThis.breraDesktopOpenGame = async (nonce, pageId, parentMountId, relativePath) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["open", nonce, pageId, parentMountId, relativePath]);
      return {
        mountId: "game-beta",
        url: "https://desktop-fixture.invalid/chosen-beta/",
        identity: "desktop-game-beta",
        name: "Beta",
      };
    };
    globalThis.breraDesktopReopenDirectory = async (kind, nonce, pageId, identity) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["reopen", kind, nonce, pageId, identity]);
      return {
        mountId: "game-beta-reopened",
        url: "https://desktop-fixture.invalid/chosen-beta/",
        identity,
        name: "Beta",
      };
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await libraryPage.goto(new URL(`file://${html}`).href);
  await click(libraryPage, "#select-folder");
  await libraryPage.locator("#game-picker .game-choice").filter({ hasText: "Group/Beta" }).click();
  await startProject(libraryPage);
  await waitForStatus(libraryPage, "Waiting input");
  assert.match(await libraryPage.locator("#console").innerText(), /Library Beta/);
  await libraryPage.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .some((call) => call[0] === "release" && call[1] === "library-parent"));
  const libraryCalls = await libraryPage.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__);
  const openGame = libraryCalls.find((call) => call[0] === "open");
  assert.ok(openGame);
  assert.deepEqual([openGame[1], openGame[3], openGame[4]], ["library-nonce", "library-parent", "Group/Beta"]);
  assert.ok(openGame[2]);
  await click(libraryPage, "#toolbar-select");
  await libraryPage.locator("#select-recent-projects .select-history-open").filter({ hasText: "Beta" }).click();
  await libraryPage.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .some((call) => call[0] === "reopen" && call[4] === "desktop-game-beta"));
  await startProject(libraryPage);
  await waitForStatus(libraryPage, "Waiting input");
  assert.match(await libraryPage.locator("#console").innerText(), /Library Beta/);
  await libraryPage.close();

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-collection",
        url: "https://desktop-fixture.invalid/extension-collection/",
        name: "Extension collection",
      },
      {
        mountId: "collection-project",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Collection project",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "collection-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: 2 extensions");
  assert.equal(await page.locator("#select-extension-label").textContent(), "2 extensions");
  assert.equal(
    await page.locator("#select-extension-label").getAttribute("title"),
    "First extension (priority 100) → Second extension (priority 100)",
  );
  await click(page, "#select-folder");
  await startProject(page);
  await page.locator("#extension-report").waitFor();
  assert.match(await page.locator("#extension-report").textContent(), /PATCH\.ERB/i);
  await page.locator("#extension-continue").click();
  await waitForStatus(page, "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Collected extension/);
  assert.deepEqual(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__), [
    ["pick", "extension", "collection-nonce"],
    ["pick", "project", "collection-nonce"],
  ]);

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-a",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Extension A",
      },
      {
        mountId: "project-slow",
        url: "https://desktop-fixture.invalid/slow-project/",
        name: "Slow project",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "race-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.showDirectoryPicker = async () => {
      throw new Error("File System Access must not be used in desktop mode");
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: Desktop test");
  await click(page, "#select-folder");
  await slowProjectStarted;
  assert.equal(await page.locator("#select-extension").isDisabled(), true);
  assert.equal(await page.locator("#clear-extension").isDisabled(), true);
  await click(page, "#clear-extension");
  assert.equal(await page.locator("#select-extension-label").textContent(), "Desktop test");
  allowSlowProject();
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  assert.deepEqual(await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__), [
    ["pick", "extension", "race-nonce"],
    ["pick", "project", "race-nonce"],
  ]);

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "project-probe-slow",
        url: "https://desktop-fixture.invalid/slow-probe/",
        name: "Slow probe",
      },
      {
        mountId: "project-probe-winner",
        url: "https://desktop-fixture.invalid/project-two/",
        name: "Probe winner",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "probe-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-folder");
  await slowProbeStarted;
  await click(page, "#select-folder");
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  allowSlowProbe();
  await page.waitForFunction(() =>
    globalThis.__BRERA_DESKTOP_CALLS__.some(
      (call) => call[0] === "release" && call[1] === "project-probe-slow",
    ),
  );
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Two/);

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-project-race",
        url: "https://desktop-fixture.invalid/project-race-extension/",
        name: "Project race extension",
      },
      {
        mountId: "project-without-extension",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Project without extension",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "project-extension-race-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-extension");
  await projectRaceExtensionStarted;
  await click(page, "#select-folder");
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  allowProjectRaceExtension();
  await page.waitForFunction(() =>
    globalThis.__BRERA_DESKTOP_CALLS__.some(
      (call) => call[0] === "release" && call[1] === "extension-project-race",
    ),
  );
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-slow",
        url: "https://desktop-fixture.invalid/slow-extension/",
        name: "Slow extension",
      },
      {
        mountId: "extension-winner",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Winning extension",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "extension-race-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-extension");
  await slowExtensionStarted;
  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: Desktop test");
  await click(page, "#clear-extension");
  allowSlowExtension();
  await page.waitForFunction(() => {
    const calls = globalThis.__BRERA_DESKTOP_CALLS__;
    return calls.some((call) => call[0] === "release" && call[1] === "extension-slow") &&
      calls.some((call) => call[0] === "release" && call[1] === "extension-winner");
  });
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");
  assert.equal(await page.locator("#clear-extension").isHidden(), true);

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "extension-a",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Extension A",
      },
      {
        mountId: "project-a",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Project A",
      },
      {
        mountId: "extension-b",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Extension B",
      },
      {
        mountId: "project-b",
        url: "https://desktop-fixture.invalid/project-two/",
        name: "Project B",
      },
      {
        mountId: "project-next",
        url: "https://desktop-fixture.invalid/next-project/",
        name: "Project next",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "on-ready-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.__holdExtensionA = false;
    globalThis.__releaseStarted = false;
    globalThis.__releaseGate = new Promise((resolve) => {
      globalThis.__allowRelease = resolve;
    });
    globalThis.breraDesktopPickDirectory = async (kind, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
      if (mountId === "extension-a" && globalThis.__holdExtensionA) {
        globalThis.__releaseStarted = true;
        await globalThis.__releaseGate;
      }
    };
  });
  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: Desktop test");
  await click(page, "#select-folder");
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  await click(page, "#select-extension");
  await waitForStatus(page, "Extensions changed. Restart to apply.");
  assert.equal(await page.locator("#select-extension-label").textContent(), "Desktop test (pending)");
  await page.evaluate(() => {
    globalThis.__holdExtensionA = true;
  });
  await click(page, "#toolbar-select");
  await click(page, "#select-folder");
  await startProject(page);
  await page.waitForFunction(() => globalThis.__releaseStarted === true);
  await click(page, "#toolbar-select");
  await click(page, "#select-folder");
  await nextProjectStarted;
  await page.evaluate(() => globalThis.__allowRelease());
  await page.waitForTimeout(100);
  assert.match(await page.locator("#status").textContent(), /^(?:Scanning|Verifying) project(?: \(|$)/);
  allowNextProject();
  await startProject(page);
  await waitForStatus(page, "Waiting input");

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "heartbeat-extension",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Heartbeat extension",
      },
      {
        mountId: "heartbeat-project",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Heartbeat project",
      },
    ];
    let heartbeatCalls = 0;
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "heartbeat-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopBeginPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["begin", pageId, nonce]);
    };
    globalThis.breraDesktopHeartbeat = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["heartbeat", pageId, nonce]);
      if (heartbeatCalls++ > 0) return;
      await new Promise((_, reject) => {
        globalThis.__REJECT_OLD_HEARTBEAT__ = () => reject(new Error("old heartbeat rejected"));
      });
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce, pageId) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce, pageId]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await page.locator("#select-extension").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__.some((call) =>
    call[0] === "heartbeat",
  ));
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide")));
  await page.locator("#select-extension").evaluate((element) => element.click());
  await waitForStatus(page, "Extension ready: Desktop test");
  await page.evaluate(() => globalThis.__REJECT_OLD_HEARTBEAT__());
  await page.waitForTimeout(50);
  await click(page, "#select-folder");
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  assert.equal(
    await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__.filter((call) => call[0] === "begin").length),
    2,
    "an old heartbeat rejection cleared the newer page session",
  );

  await page.reload();
  await page.evaluate(() => {
    const mounts = [
      {
        mountId: "page-extension",
        url: "https://desktop-fixture.invalid/extension/",
        name: "Page extension",
      },
      {
        mountId: "page-project",
        url: "https://desktop-fixture.invalid/project-one/",
        name: "Page project",
      },
    ];
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "page-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopBeginPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["begin", pageId, nonce]);
    };
    globalThis.breraDesktopEndPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["end", pageId, nonce]);
    };
    globalThis.breraDesktopHeartbeat = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["heartbeat", pageId, nonce]);
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce, pageId) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce, pageId]);
      return mounts.shift() ?? null;
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await click(page, "#select-extension");
  await waitForStatus(page, "Extension ready: Desktop test");
  await click(page, "#select-folder");
  await startProject(page);
  await waitForStatus(page, "Waiting input");
  const pageSession = await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__);
  assert.equal(pageSession[0][0], "begin");
  assert.equal(pageSession[1][0], "heartbeat");
  assert.equal(pageSession[1][1], pageSession[0][1]);
  assert.equal(pageSession.filter((call) => call[0] === "begin").length, 1);
  assert.ok(pageSession.filter((call) => call[0] === "pick").every((call) => call[3] === pageSession[0][1]));
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide")));
  await page.waitForFunction(() => {
    const calls = globalThis.__BRERA_DESKTOP_CALLS__;
    return calls.some((call) => call[0] === "release" && call[1] === "page-extension") &&
      calls.some((call) => call[0] === "release" && call[1] === "page-project");
  });
  assert.ok((await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__))
    .some((call) => call[0] === "end" && call[1] === pageSession[0][1]));

  await page.reload();
  await page.evaluate(() => {
    let firstPageId = null;
    let heartbeatCalls = 0;
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "retirement-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.breraDesktopBeginPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["begin", pageId, nonce]);
      if (firstPageId === null) {
        firstPageId = pageId;
        return;
      }
      if (pageId === firstPageId) throw new Error("BRERA_DESKTOP_PAGE_RETIRED: page already closed");
    };
    globalThis.breraDesktopHeartbeat = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["heartbeat", pageId, nonce]);
      heartbeatCalls += 1;
      if (heartbeatCalls === 2) throw new Error("desktop page session unavailable");
      if (heartbeatCalls === 4) throw new Error("BRERA_DESKTOP_PAGE_EXPIRED: lease timed out");
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce, pageId) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce, pageId]);
      return null;
    };
    globalThis.breraDesktopReleaseMount = async () => {};
  });
  await click(page, "#select-folder");
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .some((call) => call[0] === "pick"));
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .filter((call) => call[0] === "heartbeat").length >= 2);
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .filter((call) => call[0] === "heartbeat").length >= 3);
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__
    .filter((call) => call[0] === "begin").length >= 2);
  await click(page, "#select-folder");
  await page.waitForFunction(() => {
    const calls = globalThis.__BRERA_DESKTOP_CALLS__;
    return calls.filter((call) => call[0] === "pick").length >= 2;
  });
  const retirementCalls = await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__);
  const retirementBegins = retirementCalls.filter((call) => call[0] === "begin");
  const retirementPicks = retirementCalls.filter((call) => call[0] === "pick");
  const retirementHeartbeats = retirementCalls.filter((call) => call[0] === "heartbeat");
  assert.equal(retirementBegins.length, 2);
  assert.notEqual(retirementBegins[0][1], retirementBegins[1][1]);
  assert.ok(retirementHeartbeats.slice(0, 4).every((call) => call[1] === retirementBegins[0][1]));
  assert.equal(retirementPicks.length, 2);
  assert.equal(retirementPicks[0][3], retirementBegins[0][1]);
  assert.equal(retirementPicks[1][3], retirementBegins[1][1]);

  const startup = await browser.newPage();
  try {
    let released = false;
    await startup.route("https://desktop-startup.invalid/**", async route => {
      const request = route.request();
      if (released) return route.fulfill({ status: 404, headers: corsHeaders() });
      if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers: corsHeaders() });
      if (request.method() !== "GET") return route.fulfill({ status: 405, headers: corsHeaders() });
      const path = new URL(request.url()).pathname;
      const bodies = {
        "/": '<a href="TEST.ERB">TEST.ERB</a>',
        "/TEST.ERB": "@SYSTEM_TITLE\nINPUT\nRETURN\n",
      };
      await route.fulfill({ status: path in bodies ? 200 : 404, headers: corsHeaders(), body: bodies[path] ?? "" });
    });
    await startup.goto(new URL(`file://${html}`).href);
    await startup.evaluate(() => {
      globalThis.__BRERA_DESKTOP__ = true;
      globalThis.__BRERA_DESKTOP_NONCE__ = "startup-nonce";
      globalThis.__BRERA_DESKTOP_CALLS__ = [];
      globalThis.breraDesktopBeginPage = async () => {};
      globalThis.breraDesktopHeartbeat = async () => {};
      globalThis.breraDesktopPickDirectory = async (...args) => {
        globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", ...args]);
        return { mountId: "startup", url: "https://desktop-startup.invalid/", name: "Startup" };
      };
    });
    await startup.exposeFunction("__releaseStartup", () => { released = true; });
    await startup.evaluate(() => {
      globalThis.breraDesktopReleaseMount = async id => {
        globalThis.__BRERA_DESKTOP_CALLS__.push(["release", id]);
        await globalThis.__releaseStartup();
      };
    });
    await click(startup, "#select-folder");
    await startup.evaluate(() => {
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (...args) {
        if (document.querySelector("#status").textContent === "Running") {
          Worker.prototype.postMessage = post;
          window.startupPaused = true;
          return;
        }
        return post.apply(this, args);
      };
    });
    await startProject(startup);
    await startup.waitForFunction(() => window.startupPaused);
    await click(startup, "#cancel-project-selection");
    await startup.locator("#start-project:enabled").waitFor();
    assert.equal(await startup.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__.filter(([kind]) => kind === "release").length), 0);
    await startProject(startup);
    await waitForStatus(startup, "Waiting input");
    assert.equal(await startup.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__.filter(([kind]) => kind === "pick").length), 1);
    await startup.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide")));
    await startup.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__.filter(([kind]) => kind === "release").length === 1);
  } finally {
    await startup.close();
  }
} finally {
  await browser.close();
  await rm(dir, { recursive: true, force: true });
}

function corsHeaders() {
  return {
    "access-control-allow-origin": "*",
    "access-control-allow-methods": "GET, HEAD, PROPFIND",
    "access-control-allow-headers": "Depth",
  };
}

async function click(page, selector) {
  await page.locator(selector).evaluate((element) => element.click());
}

async function waitForStatus(page, expected) {
  try {
    await page.waitForFunction(
      (value) => document.querySelector("#status")?.textContent === value,
      expected,
      { timeout: 60_000 },
    );
  } catch (error) {
    const state = await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      calls: globalThis.__BRERA_DESKTOP_CALLS__,
    }));
    throw new Error(`expected status ${JSON.stringify(expected)}, got ${JSON.stringify(state)}`, {
      cause: error,
    });
  }
}

async function startProject(page) {
  await page.locator("#start-project").click({ timeout: 60_000 });
}
