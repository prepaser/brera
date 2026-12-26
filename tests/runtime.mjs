import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { promisify } from "node:util";
import { gzipSync, gunzipSync } from "node:zlib";
import { decode, encode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";

const exec = promisify(execFile);
if (process.env.BRERA_SKIP_BUILD !== "1") {
  await exec("go", [
    "run",
    "./cmd/brera-gen",
    "-src",
    "runtime",
    "-out",
    "brera.html",
    "-minify",
  ]);
}

const browser = await launchChromium();
let fixtureServer;
try {
  const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  if (process.env.BRERA_RUNTIME_TRACE === "1") {
    const evaluate = page.evaluate.bind(page);
    page.evaluate = (...args) => {
      const caller = new Error().stack?.split("\n")[2]?.trim() ?? "evaluate";
      console.error(`runtime trace start: ${caller}`);
      return evaluate(...args).finally(() => console.error(`runtime trace end: ${caller}`));
    };
  }
  await page.goto(new URL("../brera.html", import.meta.url).href);
  const result = await withDeadline(page.evaluate(async () => {
    const waitForRuntime = async (runtime, events, label, action) => {
      let timer;
      try {
        await Promise.race([
          action(),
          new Promise((_, reject) => {
            timer = setTimeout(() => reject(new Error(`${label} timed out; recent events: ${JSON.stringify(events.slice(-8).map((event) => ({ type: event.type, code: event.fault?.code })))}`)), 30_000);
          }),
        ]);
      } catch (error) {
        try { runtime.dispose(); } catch {}
        throw error;
      } finally {
        clearTimeout(timer);
      }
    };
    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onblocked = () => resolve();
      request.onerror = () => reject(request.error);
    });
    const events = [];
    const diagnostics = [];
    const audio = [];
    const writes = [];
    const deletes = [];
    let state = "running";
    let finish;
    const finished = new Promise((resolve) => {
      finish = resolve;
    });
    const runtime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        events.push(event);
        if (event.type === "halt" || event.type === "fault") {
          state = event.type === "halt" ? "halted" : "faulted";
          finish();
        }
      },
      onDiagnostic(diagnostic) {
        diagnostics.push(diagnostic);
      },
      host: {
        async writeFile(path, data) {
          writes.push({ path, data });
        },
        async deleteFile(path) {
          deletes.push(path);
        },
        async audio(command, path, value) {
          audio.push({ command, path, value });
          return 1;
        },
      },
    });
    const methods = Object.keys(runtime).sort();
    await runtime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/TEST.ERB",
          layer: 0,
          text: '#DIM SAVEDATA SAVE_VALUE, 2\n@SYSTEM_TITLE\nX = 7\nY = MOUSESKIP()\nSAVE_VALUE:1 = 88\nAWAIT 1\nSAVEDATA 2, "browser slot"\nDELDATA 2\nRESULT = 41\nPLAYBGM "title.ogg"\nZ = RESULT\nPRINT prefix\nPRINTSINGLE clipped\nPRINTVL X * 6\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(runtime, events, "initial runtime", async () => {
      await runtime.start();
      await finished;
    });
    const inspection = await runtime.inspect();
    runtime.dispose();
    const compileDiagnostics = [];
    const invalidRuntime = await globalThis.Brera.createRuntime({
      onDiagnostic(diagnostic) {
        compileDiagnostics.push(diagnostic);
      },
    });
    let compileError;
    try {
      await invalidRuntime.load({
        profile: "emuEe",
        sources: [
          {
            path: "ERB/BROKEN.ERB",
            layer: 0,
            text: "#FUNCTION\n@SYSTEM_TITLE\nRETURN\n",
          },
        ],
      });
    } catch (error) {
      compileError = {
        name: error.name,
        message: error.message,
        diagnostics: error.diagnostics,
      };
    } finally {
      invalidRuntime.dispose();
    }
    const savedSlotText = new TextDecoder().decode(writes[0].data);
    const loadEvents = [];
    let finishLoad;
    const loadFinished = new Promise((resolve) => {
      finishLoad = resolve;
    });
    const loadedRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        loadEvents.push(event);
        if (event.type === "needInput" || event.type === "fault") finishLoad();
      },
      host: {
        async readFile(path) {
          return writes.find((write) => write.path === path)?.data ?? null;
        },
      },
    });
    await loadedRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/LOAD.ERB",
          layer: 0,
          text: '#DIM SAVEDATA SAVE_VALUE, 2\n@SYSTEM_TITLE\nLOADDATA 2\nPRINTL wrong\nRETURN\n@EVENTLOAD\nPRINTL loaded\nRETURN\n@SHOW_SHOP\nPRINTVL SAVE_VALUE:1\n@USERSHOP\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(loadedRuntime, loadEvents, "loaded runtime", async () => {
      await loadedRuntime.start();
      await loadFinished;
    });
    loadedRuntime.dispose();
    const existsEvents = [];
    let finishExists;
    const existsFinished = new Promise((resolve) => {
      finishExists = resolve;
    });
    const existsRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        existsEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishExists();
      },
      host: {
        async readFile(path) {
          return path === "data/present.dat" || path === "sound/hit.wav"
            ? new Uint8Array()
            : null;
        },
        lineString(pattern) {
          return pattern.repeat(4);
        },
      },
    });
    await existsRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/EXISTS.ERB",
          layer: 0,
          text: '#DIM FOUND\n@SYSTEM_TITLE\nFOUND = EXISTFILE("data/present.dat")\nIF EXISTFILE("data/missing.dat")\nPRINTL wrong\nENDIF\nPRINTVL FOUND\nPRINTVL EXISTSOUND("hit.wav")\nEXISTSOUND "missing.wav"\nPRINTVL RESULT\nPRINTSL GETLINESTR(\"=\")\nPRINTSL DRAWLINESTR\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(existsRuntime, existsEvents, "file existence runtime", async () => {
      await existsRuntime.start();
      await existsFinished;
    });
    existsRuntime.dispose();
    const esavDocument = {
      fileType: 2,
      code: 12345n,
      version: 100n,
      description: "browser dat",
      characters: [],
      variables: [
        {
          key: "MONEY",
          value: { type: "int", value: 777n },
        },
      ],
    };
    const datBytes = await globalThis.Brera.codecs.dat.encode(esavDocument);
    const codecFrame = document.createElement("iframe");
    document.body.append(codecFrame);
    const frameBytes = new codecFrame.contentWindow.Uint8Array(datBytes.byteLength);
    frameBytes.set(datBytes);
    const decodedDat = await globalThis.Brera.codecs.dat.decode(frameBytes.buffer).finally(() => codecFrame.remove());
    const rsavDocument = {
      code: 12345,
      version: 100,
      description: "browser rsav",
      body: { variables: { MONEY: 777n }, local_variables: {} },
    };
    const rsavBytes = await globalThis.Brera.codecs.rsav.encode(rsavDocument);
    const decodedRsav = await globalThis.Brera.codecs.rsav.decode(rsavBytes);
    const sharedRsavValue = { value: 778n };
    const rsavEdgeDocument = {
      code: 12345,
      version: 100,
      description: "browser rsav edges",
      body: {
        variables: {
          left: sharedRsavValue,
          right: sharedRsavValue,
          view: new DataView(Uint8Array.of(3, 4).buffer),
          typed: new Uint16Array([5, 6]),
          date: new Date("2026-01-02T03:04:05.000Z"),
        },
        local_variables: {},
      },
    };
    const rsavEdgeBytes = await globalThis.Brera.codecs.rsav.encode(rsavEdgeDocument, { compressed: false });
    const decodedRsavEdges = await globalThis.Brera.codecs.rsav.decode(rsavEdgeBytes);
    const invalidRsavRoots = [];
    for (const body of [
      new DataView(Uint8Array.of(1, 2).buffer),
      new Uint16Array([1, 2]),
      new Date("2026-01-02T03:04:05.000Z"),
      { variables: { value: new Date(Number.NaN) }, local_variables: {} },
      JSON.parse('{"variables":{"__proto__":123},"local_variables":{}}'),
      { variables: { [String.fromCharCode(0xd800)]: 123 }, local_variables: {} },
    ]) {
      try {
        await globalThis.Brera.codecs.rsav.encode({
          code: 1,
          version: 1,
          description: "invalid root",
          body,
        }, { compressed: false });
        invalidRsavRoots.push(false);
      } catch {
        invalidRsavRoots.push(true);
      }
    }
    const globalBytes = await globalThis.Brera.codecs.esav.encode({
      fileType: 1,
      code: 0,
      version: 0,
      description: "browser global",
      characters: [],
      variables: [
        {
          key: "BROWSER_GLOBAL",
          value: {
            type: "intArray",
            value: { dimensions: [1], values: [77n] },
          },
        },
      ],
    });
    const variableBytes = await globalThis.Brera.codecs.esav.encode({
      ...esavDocument,
      code: 0n,
      version: 0n,
      description: "browser variables",
    });
    const characterBytes = await globalThis.Brera.codecs.esav.encode({
      ...esavDocument,
      fileType: 3,
      code: 0n,
      version: 0n,
      description: "browser characters",
      variables: [],
    });
    const characterLoadBytes = await globalThis.Brera.codecs.esav.encode({
      fileType: 3,
      code: 0n,
      version: 0n,
      description: "browser party",
      characters: [
        [
          {
            key: "BROWSER_CHARA",
            value: {
              type: "intArray",
              value: { dimensions: [1], values: [55n] },
            },
          },
        ],
      ],
      variables: [],
    });
    const globalEvents = [];
    const globalWrites = [];
    let finishGlobal;
    const globalFinished = new Promise((resolve) => {
      finishGlobal = resolve;
    });
    const globalRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        globalEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishGlobal();
      },
      host: {
        async readFile(path) {
          return path === "global.sav" ? globalBytes : null;
        },
        async writeFile(path, data) {
          globalWrites.push({ path, data });
        },
      },
    });
    await globalRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/GLOBAL.ERB",
          layer: 0,
          text: "#DIM GLOBAL SAVEDATA BROWSER_GLOBAL = 1\n@SYSTEM_TITLE\nLOCAL = CHKGLOBALDATA(0)\nPRINTFORML {LOCAL}:[%RESULTS%]\nLOADGLOBAL\nPRINTFORML {RESULT}:{BROWSER_GLOBAL}\nSAVEGLOBAL\nRETURN\n",
        },
      ],
    });
    await waitForRuntime(globalRuntime, globalEvents, "global save runtime", async () => {
      await globalRuntime.start();
      await globalFinished;
    });
    globalRuntime.dispose();
    const writtenGlobalText = new TextDecoder().decode(globalWrites[0].data);
    const dataEvents = [];
    let finishData;
    const dataFinished = new Promise((resolve) => {
      finishData = resolve;
    });
    const dataRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        dataEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishData();
      },
      host: {
        async readFile(path) {
          if (path === "dat/var_profile.dat") return variableBytes;
          if (path === "dat/chara_party.dat" || path === "dat/var_wrong.dat") {
            return characterBytes;
          }
          return null;
        },
      },
    });
    await dataRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/DATA.ERB",
          layer: 0,
          text: '@SYSTEM_TITLE\nLOCAL = CHKVARDATA("profile")\nPRINTFORML {LOCAL}:[%RESULTS%]\nLOCAL = CHKCHARADATA("party")\nPRINTFORML {LOCAL}:[%RESULTS%]\nLOCAL = CHKVARDATA("wrong")\nPRINTFORML {LOCAL}:[%RESULTS%]\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(dataRuntime, dataEvents, "data check runtime", async () => {
      await dataRuntime.start();
      await dataFinished;
    });
    dataRuntime.dispose();
    const characterEvents = [];
    const characterWrites = [];
    let finishCharacter;
    const characterFinished = new Promise((resolve) => {
      finishCharacter = resolve;
    });
    const characterRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        characterEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishCharacter();
      },
      host: {
        async readFile(path) {
          return path === "dat/chara_party.dat" ? characterLoadBytes : null;
        },
        async writeFile(path, data) {
          characterWrites.push({ path, data });
        },
      },
    });
    await characterRuntime.load({
      profile: "emuEe",
      dataFiles: [{ path: "emuera.config", text: "SystemSaveInBinary:YES\n" }],
      sources: [
        {
          path: "ERB/CHARACTER.ERB",
          layer: 0,
          text: '#DIM SAVEDATA CHARADATA BROWSER_CHARA\n@SYSTEM_TITLE\nADDVOIDCHARA\nBROWSER_CHARA:0:0 = 11\nLOADCHARA "party"\nPRINTFORML {RESULT}:{CHARANUM}:{BROWSER_CHARA:0:0},{BROWSER_CHARA:1:0}\nSAVECHARA "out", "browser export", 1, 0\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(characterRuntime, characterEvents, "character save runtime", async () => {
      await characterRuntime.start();
      await characterFinished;
    });
    characterRuntime.dispose();
    const writtenCharacters = await globalThis.Brera.codecs.esav.decode(
      characterWrites[0].data,
    );
    const textEvents = [];
    const textFiles = new Map();
    let finishText;
    const textFinished = new Promise((resolve) => {
      finishText = resolve;
    });
    const textRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        textEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishText();
      },
      host: {
        async readFile(path) {
          return textFiles.get(path) ?? null;
        },
        async writeFile(path, data) {
          textFiles.set(path, data);
        },
      },
    });
    await textRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/TEXT.ERB",
          layer: 0,
          text: '@SYSTEM_TITLE\nPRINTVL SAVETEXT("browser text", "notes/session.json")\nPRINTSL LOADTEXT("notes/session.txt")\nRETURN\n',
        },
      ],
    });
    await waitForRuntime(textRuntime, textEvents, "text save runtime", async () => {
      await textRuntime.start();
      await textFinished;
    });
    textRuntime.dispose();
    const clockEvents = [];
    let finishClock;
    const clockFinished = new Promise((resolve) => {
      finishClock = resolve;
    });
    const clockRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        clockEvents.push(event);
        if (event.type === "halt" || event.type === "fault") finishClock();
      },
    });
    await clockRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/CLOCK.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nGETTIME\nPRINTVL RESULT > 0\nPRINTSL RESULTS\nPRINTVL GETTIME() > 0\nPRINTVL GETSECOND() > 0\nPRINTVL GETMILLISECOND() > 0\nPRINTSL GETTIMES()\nRESULT = DT_CREATE(\"clock\")\nPRINTVL DT_ROW_ADD(\"clock\")\nPRINTVL DT_ROW_ADD(\"clock\")\nRETURN\n",
        },
      ],
    });
    await waitForRuntime(clockRuntime, clockEvents, "clock runtime", async () => {
      await clockRuntime.start();
      await clockFinished;
    });
    clockRuntime.dispose();
    const defaultTitleEvents = [];
    const defaultTitleRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        defaultTitleEvents.push(event);
      },
    });
    await defaultTitleRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/DEFAULT_TITLE.ERB",
          layer: 0,
          text: "@START\nPRINTL wrong\nRETURN\n@EVENTFIRST\nPRINTVL CHARANUM\nINPUT\nRETURN\n",
        },
      ],
    });
    await waitForRuntime(defaultTitleRuntime, defaultTitleEvents, "default title runtime", async () => {
      await defaultTitleRuntime.start();
      await defaultTitleRuntime.submitInput("0");
      await new Promise((resolve, reject) => {
        const deadline = performance.now() + 5_000;
        const poll = () => {
          if (defaultTitleEvents.filter(({ type }) => type === "needInput").length >= 2) {
            resolve();
          } else if (performance.now() >= deadline) {
            reject(new Error(`default title did not enter EVENTFIRST; recent events: ${defaultTitleEvents.slice(-8).map((event) => event.type).join(", ")}`));
          } else {
            setTimeout(poll);
          }
        };
        poll();
      });
    });
    defaultTitleRuntime.dispose();
    const timedInputEvents = [];
    const timedInputRuntime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        timedInputEvents.push(event);
      },
    });
    await timedInputRuntime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/TIMED_INPUT.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nTINPUT 1000, 9\nPRINTVL RESULT\nINPUT\nRETURN\n",
        },
      ],
    });
    const nativeSetTimeout = globalThis.setTimeout;
    let staleTimeout = null;
    try {
      await waitForRuntime(timedInputRuntime, timedInputEvents, "timed input runtime", async () => {
        globalThis.setTimeout = (callback, delay, ...args) => {
          const input = timedInputEvents.at(-1);
          if (staleTimeout === null && input?.type === "needInput" && input.timeoutMs === 1000 && delay <= input.timeoutMs) {
            staleTimeout = () => callback(...args);
            return 2_147_483_647;
          }
          return nativeSetTimeout(callback, delay, ...args);
        };
        try {
          await timedInputRuntime.start();
        } finally {
          globalThis.setTimeout = nativeSetTimeout;
        }
        const timedSubmission = timedInputRuntime.submitInput("4");
        await staleTimeout();
        await timedSubmission;
        await new Promise((resolve, reject) => {
          const deadline = performance.now() + 5_000;
          const poll = () => {
            if (timedInputEvents.filter(({ type }) => type === "needInput").length >= 2) {
              resolve();
            } else if (performance.now() >= deadline) {
              reject(new Error(`timed input did not reach its next generation; recent events: ${timedInputEvents.slice(-8).map((event) => event.type).join(", ")}`));
            } else {
              nativeSetTimeout(poll);
            }
          };
          poll();
        });
      });
    } finally {
      globalThis.setTimeout = nativeSetTimeout;
    }
    timedInputRuntime.dispose();
    return {
      apiVersion: globalThis.Brera.apiVersion,
      methods,
      state,
      events,
      diagnostics,
      audio,
      deletes,
      savedSlot: {
        path: writes[0].path,
        utf8Bom:
          writes[0].data[0] === 0xef &&
          writes[0].data[1] === 0xbb &&
          writes[0].data[2] === 0xbf,
        marker: savedSlotText.includes("__EMUERA_1808_STRAT__"),
        description: savedSlotText.split(/\r?\n/)[2],
        value: savedSlotText.includes("SAVE_VALUE\r\n0\r\n88\r\n__FINISHED"),
      },
      loadOutput: loadEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      existsOutput: existsEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      globalOutput: globalEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      writtenGlobal: {
        path: globalWrites[0].path,
        marker: writtenGlobalText.includes("__EMUERA_1808_STRAT__"),
        value: writtenGlobalText.includes("BROWSER_GLOBAL\r\n77\r\n__FINISHED"),
      },
      dataOutput: dataEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      characterOutput: characterEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      writtenCharacters: {
        path: characterWrites[0].path,
        fileType: writtenCharacters.fileType,
        description: writtenCharacters.description,
        userVariables: writtenCharacters.userCharacterVariables,
        values: writtenCharacters.characters.map(
          (entries) => entries.find(({ key }) => key === "BROWSER_CHARA")?.value,
        ),
      },
      textOutput: textEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      textFile: {
        path: [...textFiles.keys()][0],
        data: new TextDecoder().decode(textFiles.get("notes/session.txt")),
      },
      clockOutput: clockEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      defaultTitle: {
        buttons: defaultTitleEvents
          .filter(({ type }) => type === "outputBatch")
          .flatMap(({ ops }) => ops)
          .filter(({ op }) => op === "button")
          .map(({ label }) => label),
        output: defaultTitleEvents
          .filter(({ type }) => type === "outputBatch")
          .flatMap(({ ops }) => ops)
          .filter(({ op }) => op === "text")
          .map(({ text }) => text),
        ranStart: defaultTitleEvents
          .filter(({ type }) => type === "outputBatch")
          .flatMap(({ ops }) => ops)
          .some(({ op, text }) => op === "text" && text === "wrong"),
      },
      timedInputRace: {
        needs: timedInputEvents.filter(({ type }) => type === "needInput").length,
        faults: timedInputEvents.filter(({ type }) => type === "fault").length,
      },
      compileDiagnostics,
      compileError,
      x: inspection.variables.get("X"),
      audioResult: inspection.variables.get("Z"),
      skippedFunctions: inspection.skippedFunctions,
      execution: inspection.execution,
      dat: {
        binary: datBytes instanceof Uint8Array,
        description: decodedDat.description,
        value: decodedDat.variables[0]?.value,
      },
      rsav: {
        binary: rsavBytes instanceof Uint8Array,
        description: decodedRsav.description,
        money: decodedRsav.body.variables.MONEY,
      },
      rsavEdges: {
        binary: rsavEdgeBytes instanceof Uint8Array,
        left: decodedRsavEdges.body.variables.left.value,
        right: decodedRsavEdges.body.variables.right.value,
        view: Array.from(decodedRsavEdges.body.variables.view),
        typed: Array.from(decodedRsavEdges.body.variables.typed),
        date: decodedRsavEdges.body.variables.date.toISOString(),
        invalidRoots: invalidRsavRoots,
      },
    };
  }), "runtime API scenarios", 180_000);
  assert.equal(result.apiVersion, 1);
  assert.deepEqual(result.methods, [
    "dispose",
    "inspect",
    "load",
    "start",
    "stop",
    "submitInput",
  ]);
  assert.equal(result.state, "halted");
  assert.deepEqual(result.skippedFunctions, []);
  assert.deepEqual(result.timedInputRace, { needs: 2, faults: 0 });
  assert.deepEqual(result.diagnostics, [
    {
      severity: "warning",
      code: "W_BUILTIN_DEPRECATED",
      message: "MOUSESKIP is deprecated; use MESSKIP instead",
      span: { source: 0, line: 4, column: 1, length: 15 },
    },
  ]);
  assert.equal(result.compileError.name, "RuntimeCompileError");
  assert.deepEqual(result.compileError.diagnostics, result.compileDiagnostics);
  assert.match(
    result.compileError.message,
    /^ERB\/BROKEN\.ERB:1:1 \[E_DIRECTIVE_SCOPE\]/,
  );
  assert.deepEqual(result.compileDiagnostics, [
    {
      severity: "error",
      code: "E_DIRECTIVE_SCOPE",
      message: "#FUNCTION is only valid inside a function",
      span: { source: 0, line: 1, column: 1, length: 9 },
    },
  ]);
  const runtimeOps = result.events
    .filter(({ type }) => type === "outputBatch")
    .flatMap(({ ops }) => ops);
  assert.deepEqual(runtimeOps[0], { op: "singleLine", text: "Now Loading..." });
  assert.deepEqual(
    runtimeOps.slice(1),
    [
      { op: "text", text: "prefix" },
      { op: "newline" },
      { op: "singleLine", text: "clipped" },
      { op: "text", text: "42" },
      { op: "newline" },
    ],
  );
  assert.deepEqual(
    result.events.find(({ type }) => type === "hostRequest"),
    {
      type: "hostRequest",
      id: 1,
      request: { kind: "timer", milliseconds: 1 },
    },
  );
  assert.deepEqual(result.x, { type: "int", value: 7 });
  assert.deepEqual(result.audioResult, { type: "int", value: 41 });
  assert.deepEqual(result.audio, [{ command: "playBgm", path: "title.ogg", value: null }]);
  assert.deepEqual(result.execution.functions, ["SYSTEM_TITLE"]);
  for (const builtin of ["SAVEDATA", "DELDATA", "AWAIT", "PLAYBGM", "PRINTVL"])
    assert.ok(result.execution.builtins.includes(builtin), builtin);
  assert.deepEqual(result.execution.specialCapabilities, ["audio"]);
  assert.deepEqual(result.deletes, ["save02.sav"]);
  assert.deepEqual(result.savedSlot, {
    path: "save02.sav",
    utf8Bom: true,
    marker: true,
    description: "browser slot",
    value: true,
  });
  assert.equal(result.loadOutput, "loaded\n88\n");
  assert.equal(result.existsOutput, "1\n1\n0\n====\n----\n");
  assert.equal(result.globalOutput, "0:[browser global]\n1:77\n");
  assert.deepEqual(result.writtenGlobal, {
    path: "global.sav",
    marker: true,
    value: true,
  });
  assert.equal(
    result.dataOutput,
    "0:[browser variables]\n0:[browser characters]\n4:[読み込み中にエラーが発生しました]\n",
  );
  assert.equal(result.characterOutput, "1:2:11,55\n");
  assert.deepEqual(result.writtenCharacters, {
    path: "dat/chara_out.dat",
    fileType: 3,
    description: "browser export",
    userVariables: ["BROWSER_CHARA"],
    values: [
      {
        type: "intArray",
        value: { dimensions: [1], values: [55] },
      },
      {
        type: "intArray",
        value: { dimensions: [1], values: [11] },
      },
    ],
  });
  assert.equal(result.textOutput, "1\nbrowser text\n");
  assert.deepEqual(result.textFile, {
    path: "notes/session.txt",
    data: "browser text",
  });
  const clockMatch = result.clockOutput.match(
    /^1\n\d{4}\/\d{2}\/\d{2} \d{2}:\d{2}:\d{2}\n1\n1\n1\n\d{4}\/\d{2}\/\d{2} \d{2}:\d{2}:\d{2}\n(\d+)\n(\d+)\n$/,
  );
  assert(clockMatch);
  assert(BigInt(clockMatch[1]) >= 621_355_968_000_000_000n);
  assert(BigInt(clockMatch[2]) > BigInt(clockMatch[1]));
  assert.deepEqual(result.defaultTitle, {
    buttons: ["[0] 最初からはじめる", "[1] ロードしてはじめる"],
    output: ["1"],
    ranStart: false,
  });
  assert.deepEqual(result.dat, {
    binary: true,
    description: "browser dat",
    value: { type: "int", value: 777 },
  });
  assert.deepEqual(result.rsav, {
    binary: true,
    description: "browser rsav",
    money: 777,
  });
  assert.deepEqual(result.rsavEdges, {
    binary: true,
    left: 778,
    right: 778,
    view: [3, 4],
    typed: [5, 0, 6, 0],
    date: "2026-01-02T03:04:05.000Z",
    invalidRoots: [true, true, true, true, true, true],
  });
  await page.reload();
  await installEmptyFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "No ERB or ERH sources found");
  assert.equal(await page.locator("#project-select").isVisible(), true);
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("loading")), false);
  await page.reload();
  await installScanRevisionFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#open-editor").click();
  await page.locator('[data-tab="source"]').click();
  await page.locator("#editor-raw-source").check();
  await page.locator("#editor-source").fill('@SYSTEM_TITLE\nINPUT\nPRINTL "new"\nRETURN\n');
  await page.evaluate(() => globalThis.__BRERA_SCAN_REVISION_FIXTURE__.hold());
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_SCAN_REVISION_FIXTURE__.state().scanStarted);
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("loading")), true);
  assert.equal(await page.locator("#editor-source-save").isDisabled(), true);
  await page.evaluate(() => {
    document.querySelector("#editor-source-save")?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
  await page.waitForTimeout(100);
  assert.match(await page.evaluate(() => globalThis.__BRERA_SCAN_REVISION_FIXTURE__.state().source), /old/);
  assert.equal(
    await page.locator(".app").evaluate((element) => element.classList.contains("loading")),
    true,
    "an old runtime event cleared the pending project loading barrier",
  );
  await page.evaluate(() => globalThis.__BRERA_SCAN_REVISION_FIXTURE__.release());
  await page.waitForFunction(() => globalThis.__BRERA_SCAN_REVISION_FIXTURE__.state().postReleaseReads > 0);
  await page.waitForFunction(() => !document.querySelector(".app")?.classList.contains("loading"));
  await page.waitForFunction(() => document.querySelector("#open-editor")?.disabled === false);
  assert.equal(await page.locator("#open-editor").isEnabled(), true);
  await page.locator("#open-editor").click();
  await page.locator('[data-tab="source"]').click();
  await page.waitForFunction(() => document.querySelector("#editor-source-save")?.disabled === false);
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  assert.match(await page.locator("#console").innerText(), /old/);
  await page.reload();
  await installCompileProgressFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => globalThis.__BRERA_COMPILE_PROGRESS_FIXTURE__.compileStarted);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_COMPILE_PROGRESS_FIXTURE__.scanStarted);
  await page.waitForTimeout(250);
  assert.match(
    await page.locator("#status").textContent(),
    /^Scanning project/,
    "superseded compile progress overwrote the newer project scan status",
  );
  await page.evaluate(() => globalThis.__BRERA_COMPILE_PROGRESS_FIXTURE__.release());
  await waitForStatus(page, "Waiting input");
  await page.reload();
  await installStaleUiFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.evaluate(() => {
    globalThis.__BRERA_STALE_UI_FIXTURE__.clipboard = new Promise((resolve) => {
      globalThis.__BRERA_STALE_UI_FIXTURE__.resolveClipboard = resolve;
    });
    navigator.clipboard.writeText = () => globalThis.__BRERA_STALE_UI_FIXTURE__.clipboard;
  });
  await page.locator("#copy-console").click();
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_STALE_UI_FIXTURE__.scanStarted);
  await page.waitForTimeout(650);
  await page.evaluate(() => globalThis.__BRERA_STALE_UI_FIXTURE__.resolveClipboard());
  await page.waitForTimeout(50);
  assert.match(
    await page.locator("#status").textContent(),
    /^Scanning project/,
    "stale runtime event or clipboard completion overwrote the active project scan status",
  );
  await page.evaluate(() => globalThis.__BRERA_STALE_UI_FIXTURE__.releaseScan());
  await waitForStatus(page, "Waiting input");
  await page.reload();
  await installProjectPickerGateFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#open-editor").click();
  await page.locator('[data-tab="repl"]').click();
  await page.locator("#editor-repl-input").fill("1 + 1");
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.started);
  assert.equal(await page.locator("#quick-save").isDisabled(), true);
  assert.equal(await page.locator("#quick-load").isDisabled(), true);
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  assert.equal(await page.locator("#editor-repl-input").isDisabled(), true);
  assert.equal(await page.locator("#editor-repl-run").isDisabled(), true);
  await page.evaluate(() => {
    document.querySelector("#editor-repl-run")?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
  await page.waitForTimeout(100);
  assert.equal(await page.locator("#editor-repl-output").textContent(), "");
  await page.evaluate(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.cancel());
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  assert.equal(await page.locator("#editor-repl-input").isDisabled(), false);
  assert.equal(await page.locator("#editor-repl-run").isDisabled(), false);
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.started >= 2);
  await page.evaluate(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.release());
  await startStagedProject(page);
  await waitForStatus(page, "Waiting input");
  assert.equal(await page.locator("#quick-save").isEnabled(), true);
  assert.equal(await page.locator("#quick-load").isEnabled(), true);
  assert.equal(await page.locator("#command-input").isEnabled(), true);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.started >= 3);
  await page.evaluate(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.fail());
  await startStagedProject(page);
  await page.locator("#project-select").waitFor({ state: "visible" });
  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  assert.equal(await page.locator("#project-select").isHidden(), true);
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  const preservedProjectConsole = await page.locator("#console").innerText();
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.started >= 4);
  await page.evaluate(() => globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__.compileFail());
  await startStagedProject(page);
  await waitForNotice(page, "TEST.ERB:");
  await page.locator("#toolbar-select").click();
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  assert.match(
    await page.locator("#console").innerText(),
    new RegExp(preservedProjectConsole.split("\n", 1)[0].replace(/[.*+?^${}()|[\]\\]/g, "\\$&")),
  );
  assert.equal(await page.locator("#command-input").isEnabled(), true);
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  await page.reload();
  await installHotkeyPickerGateFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  const hotkeyInputGeneration = await page.locator("#status").getAttribute("data-input-generation");
  assert.ok(hotkeyInputGeneration);
  await page.locator("#console").evaluate((element) => {
    const toggle = (repeat) => element.dispatchEvent(new KeyboardEvent("keydown", {
      key: "d", code: "KeyD", keyCode: 68, ctrlKey: true, repeat, bubbles: true,
    }));
    toggle(false);
    const status = document.querySelector("#status").textContent;
    if (status !== "Hotkeys on") throw new Error(`Ctrl+D did not enable hotkeys: ${status}`);
    toggle(true);
    if (document.querySelector("#status").textContent !== status) throw new Error("repeated Ctrl+D toggled hotkeys");
    toggle(false);
    element.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", keyCode: 68, bubbles: true }));
  });
  await page.evaluate(() => {
    const postMessage = Worker.prototype.postMessage;
    let started = false;
    let responded = false;
    let releaseHotkey = () => {};
    Worker.prototype.postMessage = function (message, transfer) {
      const packet = message?.packet;
      const hotkey = packet instanceof ArrayBuffer &&
        new TextDecoder().decode(new Uint8Array(packet)).includes("hotkey");
      if (hotkey && !started) {
        started = true;
        const worker = this;
        const id = message.id;
        const onResponse = (event) => {
          if (event.data?.id !== id) return;
          worker.removeEventListener("message", onResponse);
          responded = true;
        };
        worker.addEventListener("message", onResponse);
        releaseHotkey = () => postMessage.call(worker, message, transfer);
        return;
      }
      return postMessage.call(this, message, transfer);
    };
    globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.installWorkerGate({
      get started() { return started; },
      get responded() { return responded; },
      release() { releaseHotkey(); },
      restore() { Worker.prototype.postMessage = postMessage; },
    });
    window.dispatchEvent(new KeyboardEvent("keydown", {
      key: "d",
      code: "KeyD",
      keyCode: 68,
      ctrlKey: true,
      bubbles: true,
    }));
    window.dispatchEvent(new KeyboardEvent("keydown", {
      key: "a",
      code: "KeyA",
      keyCode: 65,
      bubbles: true,
    }));
  });
  await page.waitForFunction(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.workerStarted);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.pickerStarted);
  await page.evaluate(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.releaseHotkey());
  await page.waitForFunction(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.workerResponded);
  await page.evaluate(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.cancelPicker());
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  assert.equal(
    await page.locator("#status").getAttribute("data-input-generation"),
    hotkeyInputGeneration,
  );
  await page.evaluate(() => globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__.restoreWorker());
  fixtureServer = createServer(async (_request, response) => {
    try {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(await readFile(new URL("../brera.html", import.meta.url)));
    } catch {
      response.destroy();
    }
  });
  await new Promise((resolve) => fixtureServer.listen(0, "127.0.0.1", resolve));
  await page.goto(`http://127.0.0.1:${fixtureServer.address().port}/`);
  await installQuickWriteGateFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#open-settings").click();
  await page.locator("#setting-quick-save-mode").selectOption("project");
  await page.locator("#open-settings").click();
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.writeStarted);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.scanStarted);
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.releaseWrite());
  await page.waitForTimeout(100);
  assert.match(
    await page.locator("#status").textContent(),
    /^Scanning project/,
    "stale quick save completion overwrote the newer project scan status",
  );
  assert.equal(await page.locator("#quick-save").isDisabled(), true);
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.releaseScan());
  await waitForStatus(page, "Waiting input");
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await waitForStatus(page, "Waiting input");
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.armRead());
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.readStarted);
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.resetScan());
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.scanStarted);
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.releaseRead());
  await page.waitForTimeout(100);
  assert.match(await page.locator("#status").textContent(), /^Scanning project/);
  assert.match(await page.locator("#console").innerText(), /A after/);
  await page.evaluate(() => globalThis.__BRERA_QUICK_GATE_FIXTURE__.releaseScan2());
  await waitForStatus(page, "Waiting input");
  await page.locator("#open-settings").click();
  await page.locator("#setting-quick-save-mode").selectOption("auto");
  await page.locator("#open-settings").click();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await new Promise((resolve, reject) => fixtureServer.close((error) => error ? reject(error) : resolve()));
  fixtureServer = undefined;
  await installStaleUiFixture(page);
  await page.evaluate(() => {
    const digest = crypto.subtle.digest.bind(crypto.subtle);
    let armed = false;
    let started = false;
    let release = () => {};
    const gate = new Promise((resolve) => {
      release = resolve;
    });
    crypto.subtle.digest = async (...args) => {
      if (armed && document.querySelector("#status")?.textContent === "Fingerprinting project") {
        armed = false;
        started = true;
        await gate;
      }
      return digest(...args);
    };
    globalThis.__BRERA_STALE_FINGERPRINT_FIXTURE__ = {
      arm() {
        armed = true;
      },
      started: () => started,
      release,
    };
  });
  await page.evaluate(() => globalThis.__BRERA_STALE_FINGERPRINT_FIXTURE__.arm());
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Fingerprinting project");
  await page.waitForFunction(() => globalThis.__BRERA_STALE_FINGERPRINT_FIXTURE__.started());
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => globalThis.__BRERA_STALE_UI_FIXTURE__.scanStarted);
  await page.evaluate(() => globalThis.__BRERA_STALE_FINGERPRINT_FIXTURE__.release());
  await page.waitForTimeout(100);
  assert.match(
    await page.locator("#status").textContent(),
    /^Scanning project/,
    "stale project fingerprint resumed the old launch during the newer project scan",
  );
  await page.evaluate(() => globalThis.__BRERA_STALE_UI_FIXTURE__.releaseScan());
  await waitForStatus(page, "Waiting input");
  await page.reload();
  await installQuickFixture(page, true);
  const toolbarStyle = () => page.locator(".toolbar").evaluate(element => {
    const settings = getComputedStyle(element.querySelector("#open-settings"));
    return {
      height: element.getBoundingClientRect().height,
      background: getComputedStyle(element).backgroundColor,
      title: element.querySelector("h1").textContent,
      name: getComputedStyle(element.querySelector(".brand-name")).color,
      separator: getComputedStyle(element.querySelector(".brand-separator")).color,
      view: getComputedStyle(element.querySelector(".brand-view")).color,
      button: [settings.color, settings.backgroundColor, settings.font, settings.textTransform, settings.boxShadow],
    };
  });
  const homeToolbar = await toolbarStyle();
  assert.equal(homeToolbar.title, "BRERA://PLAYER");
  await page.locator("#select-folder").evaluate((element) => element.click());
  await startStagedProject(page);
  await page.waitForFunction(() => document.querySelector("#project-select")?.hidden === true);
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("loading")), true);
  assert.deepEqual(await toolbarStyle(), homeToolbar);
  assert.equal(await page.locator(".app").getAttribute("aria-busy"), "true");
  await page.evaluate(() => {
    globalThis.__BRERA_LOADING_LAYOUT__ = null;
    globalThis.__BRERA_MEASURE_LAYOUT__ = () => {
      const bounds = selector => {
        const { x, y, width, height } = document.querySelector(selector).getBoundingClientRect();
        return { x, y, width, height };
      };
      return { console: bounds("#console"), inputBar: bounds("#input-line") };
    };
    new MutationObserver(() => {
      const loading = document.querySelector(".app")?.classList.contains("loading");
      const text = document.querySelector("#console")?.textContent ?? "";
      if (loading && text.includes("Fixture Loading...") && !globalThis.__BRERA_LOADING_LAYOUT__) {
        globalThis.__BRERA_LOADING_LAYOUT__ = {
          ...globalThis.__BRERA_MEASURE_LAYOUT__(),
          windowWidth: getComputedStyle(document.querySelector("#console")).getPropertyValue("--emuera-window-width").trim(),
          inputHidden: document.querySelector("#input-line").hidden,
          inputDisabled: document.querySelector("#command-input").disabled,
          sendDisabled: document.querySelector("#send-input").disabled,
        };
      }
    }).observe(document.querySelector("#console"), { childList: true, subtree: true });
  });
  await page.evaluate(() => globalThis.__BRERA_RELEASE_PROJECT__?.());
  await waitForStatus(page, "Waiting input");
  await page.waitForFunction(() => !document.querySelector(".app")?.classList.contains("loading"));
  const preview = await page.evaluate(() => globalThis.__BRERA_LOADING_LAYOUT__);
  assert.ok(preview, "loading label must be rendered before startup finishes");
  const { windowWidth, inputHidden, inputDisabled, sendDisabled, ...loadingLayout } = preview;
  assert.equal(windowWidth, "640px");
  assert.equal(inputHidden, false);
  assert.equal(inputDisabled, true);
  assert.equal(sendDisabled, true);
  assert.deepEqual(loadingLayout, await page.evaluate(() => globalThis.__BRERA_MEASURE_LAYOUT__()), "console and input bar moved after loading");
  assert.deepEqual(await toolbarStyle(), homeToolbar);
  assert.equal(await page.locator(".app").getAttribute("aria-busy"), "false");
  const initialOutput = await page.locator("#console").innerText();
  assert.match(
    initialOutput,
    /^Fixture Loading\.\.\.\nFixture Loading\.\.\.\n2\nTestSubject\n/,
  );
  assert.match(initialOutput, /321/);
  assert.match(initialOutput, /654/);
  assert.match(initialOutput, /C, sense/);
  assert.match(initialOutput, /5/);
  assert.match(initialOutput, /12credits/);
  assert.match(initialOutput, /1/);
  assert.match(initialOutput, /(?:=-)+/);
  const consoleDisplay = await page.locator("#console").evaluate((element) => {
    const columns = Number(element.dataset.consoleColumns);
    const rules = element.innerText
      .split("\n")
      .filter((value) => /^(?:=-)+=?$/.test(value));
    const ruleWidths = [...element.querySelectorAll(".line")]
      .filter((line) => /^(?:=-)+=?$/.test(line.textContent ?? ""))
      .map((line) => {
        const range = document.createRange();
        range.selectNodeContents(line);
        return range.getBoundingClientRect().width;
      });
    const contentRight = element.getBoundingClientRect().left + element.clientLeft + element.clientWidth;
    const ruleOverflow = [...element.querySelectorAll(".line")]
      .filter((line) => /^(?:=-)+=?$/.test(line.textContent ?? ""))
      .map((line) => {
        const range = document.createRange();
        range.selectNodeContents(line);
        return range.getBoundingClientRect().right - contentRight;
      });
    const style = getComputedStyle(element);
    const firstText = element.querySelector(".line span");
    const firstLine = element.querySelector(".line:first-child")?.getBoundingClientRect();
    const lastLine = element.querySelector(".line:last-child")?.getBoundingClientRect();
    const bounds = element.getBoundingClientRect();
    const playfield = element.closest(".playfield")?.getBoundingClientRect();
    return {
      sized: element.classList.contains("emuera-sized"),
      width: element.getBoundingClientRect().width,
      contentWidth: element.clientWidth,
      scrollbarWidth: element.offsetWidth - element.clientWidth,
      height: element.getBoundingClientRect().height,
      fontSize: style.fontSize,
      lineHeight: style.lineHeight,
      resize: style.resize,
      foreground: getComputedStyle(firstText ?? element).color,
      playfieldHeight: playfield?.height ?? 0,
      firstLineGap: (firstLine?.top ?? bounds.top) - bounds.top,
      lastLineGap: bounds.bottom - (lastLine?.bottom ?? bounds.bottom),
      overlay: getComputedStyle(element, "::before").content,
      columns,
      ruleLengths: rules.map((line) => line.length),
      ruleWidths,
      ruleOverflow,
    };
  });
  assert.equal(consoleDisplay.sized, true);
  assert.equal(consoleDisplay.width, 640 + consoleDisplay.scrollbarWidth);
  assert.equal(consoleDisplay.contentWidth, 640);
  assert.ok(consoleDisplay.scrollbarWidth > 0);
  assert.equal(consoleDisplay.height, consoleDisplay.playfieldHeight);
  assert.equal(consoleDisplay.fontSize, "16px");
  assert.equal(consoleDisplay.lineHeight, "20px");
  assert.equal(consoleDisplay.resize, "vertical");
  assert.equal(consoleDisplay.foreground, "rgb(255, 255, 255)");
  assert.ok(consoleDisplay.firstLineGap > 20, JSON.stringify(consoleDisplay));
  assert.ok(Math.abs(consoleDisplay.lastLineGap) <= 2, JSON.stringify(consoleDisplay));
  assert.equal(consoleDisplay.overlay, "none");
  assert.equal(consoleDisplay.columns, 79, JSON.stringify(consoleDisplay));
  assert.deepEqual(consoleDisplay.ruleLengths, [consoleDisplay.columns, consoleDisplay.columns]);
  assert.ok(consoleDisplay.ruleWidths.every((width) => width > 629 && width <= 638), JSON.stringify(consoleDisplay));
  assert.ok(consoleDisplay.ruleOverflow.every((overflow) => overflow <= 0), JSON.stringify(consoleDisplay));
  const heightFallback = await page.locator("#console").evaluate(async (element) => {
    element.classList.remove("console-height-maximized");
    element.style.removeProperty("--emuera-window-height");
    await new Promise((resolve) => requestAnimationFrame(resolve));
    const style = getComputedStyle(element);
    const result = { maxHeight: style.maxHeight, minHeight: style.minHeight };
    element.style.setProperty("--emuera-window-height", "360px");
    element.classList.add("console-height-maximized");
    return result;
  });
  assert.notEqual(heightFallback.maxHeight, "none");
  assert.notEqual(heightFallback.minHeight, "auto");
  assert.equal(await page.locator("#console-size").isHidden(), true);
  await page.locator("#setting-show-console-size").evaluate((element) => {
    element.checked = true;
    element.dispatchEvent(new Event("change", { bubbles: true }));
  });
  assert.match(await page.locator("#console-size").textContent(), /^640×\d+ · \d+ cols$/);
  assert.equal(await page.locator("#console-size").evaluate((element) => element.parentElement?.classList.contains("playfield")), true);
  assert.equal(await page.locator("#console-size").evaluate((element) => getComputedStyle(element).position), "absolute");
  assert.equal(
    await page.locator("#console-size").evaluate((element) => {
      const size = element.getBoundingClientRect();
      const console = document.querySelector("#console")?.getBoundingClientRect();
      return console && (size.right <= console.left || size.left >= console.right);
    }),
    true,
  );
  await page.locator("#toolbar-select").click();
  assert.equal(await page.locator("#console-size").isHidden(), true);
  await page.locator("#toolbar-select").click();
  assert.equal(await page.locator("#console-size").isVisible(), true);
  await page.locator("#setting-maximize-console-height").evaluate((element) => {
    element.checked = false;
    element.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.waitForFunction(() => document.querySelector("#console")?.getBoundingClientRect().height === 360);
  await page.locator("#setting-maximize-console-height").evaluate((element) => {
    element.checked = true;
    element.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.waitForFunction(() => {
    const console = document.querySelector("#console")?.getBoundingClientRect();
    const playfield = document.querySelector(".playfield")?.getBoundingClientRect();
    return console && playfield && console.height === playfield.height;
  });
  await page.locator("#console").evaluate((element) => { element.style.height = "280px"; });
  await page.waitForFunction(() => document.querySelector("#console")?.getBoundingClientRect().height === 280);
  await page.waitForFunction(() => document.querySelector("#reset-console-size")?.disabled === false);
  await page.locator("#open-settings").click();
  assert.equal(
    await page.evaluate(() => {
      const toolbar = document.querySelector(".toolbar")?.getBoundingClientRect();
      const panel = document.querySelector("#settings-panel")?.getBoundingClientRect();
      return Boolean(toolbar && panel && panel.top >= toolbar.bottom + 8);
    }),
    true,
  );
  assert.equal(await page.locator("#reset-console-size").isVisible(), true);
  assert.equal(await page.locator("#reset-console-size").evaluate((element) => element.closest("#settings-panel") !== null), true);
  await page.locator("#reset-console-size").click();
  assert.equal(await page.locator("#console").evaluate((element) => element.style.height), "");
  assert.equal(await page.locator("#reset-console-size").isDisabled(), true);
  await page.locator("#open-settings").click();
  await page.locator("#input-toggle").click();
  assert.equal(await page.locator("#input-line").evaluate((element) => element.classList.contains("collapsed")), true);
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("input-collapsed")), true);
  assert.equal(await page.locator("#input-toggle").getAttribute("aria-expanded"), "false");
  assert.equal(await page.locator("#command-input").isHidden(), true);
  assert.equal(JSON.parse(await page.evaluate(() => localStorage.getItem("brera.settings"))).inputCollapsed, true);
  await page.waitForTimeout(100);
  await page.reload();
  await installQuickFixture(page);
  await page.waitForFunction(() => document.querySelector("#input-line")?.classList.contains("collapsed"));
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await page.locator("#command-input").isHidden(), true);
  await page.locator("#input-toggle").click();
  assert.equal(await page.locator("#input-toggle").getAttribute("aria-expanded"), "true");
  assert.equal(await page.locator("#command-input").isVisible(), true);
  assert.equal(await page.locator("#command-input").evaluate((element) => document.activeElement === element), true);
  assert.equal(await page.locator("button.console-choice:enabled").textContent(), "Pick");
  await page.locator("button.console-choice:enabled").hover();
  assert.equal(
    await page.locator("button.console-choice:enabled").evaluate((element) => getComputedStyle(element).outlineColor),
    "rgb(202, 201, 196)",
  );
  await page.locator("#open-settings").click();
  await page.locator("#setting-rolling-replay").check();
  await page.locator("#open-settings").click();
  await page.waitForTimeout(100);
  await page.locator("#quick-save").click();
  await waitForNotice(page, "Quick saved");
  await page.reload();
  await installQuickFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#command-input").fill("invalid");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Waiting input");
  await page.waitForFunction(
    () => document.querySelector("#command-input")?.title === "INPUT requires a decimal integer",
  );
  assert.equal(await page.locator("#command-input").isEnabled(), true);
  await page.locator("#command-input").fill("9");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  assert.equal(await page.locator("button.console-choice:enabled").count(), 0);
  await page.evaluate(() => {
    const postMessage = Worker.prototype.postMessage;
    const picker = window.showDirectoryPicker;
    let started = false;
    let releaseRestore = () => {};
    let cancelPicker = () => {};
    let restoreResponses = 0;
    Worker.prototype.postMessage = function (message, transfer) {
      const packet = message?.packet;
      const restore = packet instanceof ArrayBuffer &&
        new TextDecoder().decode(new Uint8Array(packet)).includes("restore");
      if (restore) {
        const id = message.id;
        const worker = this;
        const onResponse = (event) => {
          if (event.data?.id !== id) return;
          worker.removeEventListener("message", onResponse);
          restoreResponses += 1;
        };
        worker.addEventListener("message", onResponse);
        if (!started) {
          started = true;
          releaseRestore = () => postMessage.call(worker, message, transfer);
          return;
        }
      }
      return postMessage.call(this, message, transfer);
    };
    window.showDirectoryPicker = () => new Promise((_, reject) => {
      cancelPicker = () => reject(new DOMException("cancelled", "AbortError"));
    });
    globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__ = {
      get started() { return started; },
      get restoreResponses() { return restoreResponses; },
      releaseRestore() { releaseRestore(); },
      cancelPicker() { cancelPicker(); },
      restore() {
        Worker.prototype.postMessage = postMessage;
        window.showDirectoryPicker = picker;
      },
    };
  });
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__.started);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.evaluate(() => globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__.releaseRestore());
  await page.waitForFunction(() => globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__.restoreResponses >= 2);
  await page.evaluate(() => globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__.cancelPicker());
  await waitForStatus(page, "Stopped");
  assert.match(await page.locator("#console").innerText(), /9/);
  await page.evaluate(() => globalThis.__BRERA_QUICK_RESTORE_SELECTION_FIXTURE__.restore());
  await page.locator("#quick-load").click();
  await waitForNotice(page, "Quick loaded");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const recentDownload = page.waitForEvent("download");
  await page.locator("#editor-replay-recent").click();
  await recentDownload;
  assert.match(await page.locator("#editor-replay-status").textContent(), /^Exported 0 recent steps/);
  await page.locator("#close-editor").click();
  await page.locator("#open-settings").click();
  await page.locator("#setting-rolling-replay").uncheck();
  await page.locator("#open-settings").click();
  await page.locator("button.console-choice:enabled").click();
  await waitForStatus(page, "Stopped");
  assert.deepEqual((await page.locator("#console").innerText()).split("\n").slice(-3), ["Pick", "7", "7"]);
  const staleChoiceStyle = await page.locator("button.console-choice:disabled").last().evaluate((element) => {
    const style = getComputedStyle(element);
    return { opacity: style.opacity, color: style.color, background: style.backgroundColor };
  });
  assert.equal(staleChoiceStyle.opacity, "1");
  await page.locator("button.console-choice:disabled").last().hover({ force: true });
  assert.equal(
    await page.locator("button.console-choice:disabled").last().evaluate((element) => getComputedStyle(element).outlineStyle),
    "none",
  );
  await page.reload();
  await installReplayFixture(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  const replayGeneration = await page.locator("#status").getAttribute("data-input-generation");
  assert.ok(replayGeneration, "replay fixture input generation");
  await page.locator("button.console-choice:enabled").click();
  await page.waitForFunction((generation) => document.querySelector("#status")?.getAttribute("data-input-generation") !== generation, replayGeneration);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const download = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const replayDownload = await download;
  const replayPath = await replayDownload.path();
  assert.ok(replayPath);
  await page.locator("#editor-replay-file").setInputFiles(replayPath);
  await page.waitForFunction(() => !document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying"));
  assert.equal(await page.locator("#editor-replay-status").textContent(), "Replay completed without divergence.");
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  const divergentReplay = decode(gunzipSync(await readFile(replayPath)), { useBigInt64: true });
  divergentReplay.steps[0].outputDigest = "0".repeat(64);
  await page.locator("#close-editor").click();
  await page.locator("#command-input").fill("37");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  await page.evaluate(() => {
    const postMessage = Worker.prototype.postMessage;
    const picker = window.showDirectoryPicker;
    let started = false;
    let responded = false;
    let releaseInput = () => {};
    let cancelPicker = () => {};
    Worker.prototype.postMessage = function (message, transfer) {
      const packet = message?.packet;
      const input = packet instanceof ArrayBuffer &&
        new TextDecoder().decode(new Uint8Array(packet)).includes("input");
      if (input && !started) {
        started = true;
        const worker = this;
        const id = message.id;
        const onResponse = (event) => {
          if (event.data?.id !== id) return;
          worker.removeEventListener("message", onResponse);
          responded = true;
        };
        worker.addEventListener("message", onResponse);
        releaseInput = () => postMessage.call(worker, message, transfer);
        return;
      }
      return postMessage.call(this, message, transfer);
    };
    window.showDirectoryPicker = () => new Promise((_, reject) => {
      cancelPicker = () => reject(new DOMException("cancelled", "AbortError"));
    });
    globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__ = {
      get started() { return started; },
      get responded() { return responded; },
      releaseInput() { releaseInput(); },
      cancelPicker() { cancelPicker(); },
      restore() {
        Worker.prototype.postMessage = postMessage;
        window.showDirectoryPicker = picker;
      },
    };
  });
  await page.locator("#editor-replay-file").setInputFiles(replayPath);
  await page.waitForFunction(() => globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__.started);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.evaluate(() => globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__.releaseInput());
  await page.waitForFunction(() => globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__.responded);
  await page.evaluate(() => globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__.cancelPicker());
  await waitForStatus(page, "Stopped");
  assert.match(await page.locator("#console").innerText(), /37/);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.waitForFunction(() =>
    !document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying"),
  );
  assert.match(await page.locator("#editor-replay-status").textContent(), /cancelled/);
  await page.evaluate(() => globalThis.__BRERA_REPLAY_SELECTION_FIXTURE__.restore());
  await page.locator("#editor-replay-file").setInputFiles({
    name: "diverges.brera-replay",
    mimeType: "application/octet-stream",
    buffer: gzipSync(encode(divergentReplay, { useBigInt64: true })),
  });
  await page.waitForFunction(() => !document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying"));
  assert.match(await page.locator("#editor-replay-status").textContent(), /replay diverged at step 1: outputDigest differs/);
  assert.equal(await page.locator("#status").textContent(), "Stopped");
  assert.match(await page.locator("#console").innerText(), /37/);
  await page.reload();
  const http = await installHttpFixture(page);
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/game/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await gameOutput(page), "HTTP project");
  assert.deepEqual(
    await page.locator("#console").evaluate((element) => ({
      foreground: getComputedStyle(element.querySelector(".line span") ?? element).color,
      background: getComputedStyle(element).backgroundColor,
    })),
    { foreground: "rgb(192, 192, 192)", background: "rgb(0, 0, 0)" },
  );
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/silent/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.waitForFunction(() =>
    Number(document.querySelector("#status")?.dataset.executionProgress ?? 0) > 0,
  );
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("loading")), false);
  assert.equal(await page.locator(".app").getAttribute("aria-busy"), "false");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/surface/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(
    await page.locator("#console").evaluate((element) => getComputedStyle(element).backgroundColor),
    "rgb(1, 2, 3)",
  );
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(
    () => getComputedStyle(document.querySelector("#console")).backgroundColor === "rgb(0, 0, 0)",
  );
  await page.reload();
  await page.locator("#select-extension-mode-url").click();
  await page.locator("#extension-url").fill("https://fixture.invalid/extension/");
  await page.locator("#apply-extension-url").click();
  await waitForStatus(page, "Extension ready: HTTP patch");
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/game/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await gameOutput(page), "Extended project");
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  await page.evaluate(() => {
    document.querySelector("#extension-url").value = "https://fixture.invalid/extension-b/";
    document.querySelector("#apply-extension-url").click();
  });
  await waitForStatus(page, "Extensions changed. Restart to apply.");
  assert.equal(await page.locator("#select-extension-label").textContent(), "2 extensions (pending)");
  await page.evaluate(() => {
    const postMessage = Worker.prototype.postMessage;
    const picker = window.showDirectoryPicker;
    let started = false;
    let responded = false;
    let releaseReload = () => {};
    let cancelPicker = () => {};
    Worker.prototype.postMessage = function (message, transfer) {
      const packet = message?.packet;
      const reload = packet instanceof ArrayBuffer &&
        new TextDecoder().decode(new Uint8Array(packet)).includes("reload");
      if (reload && !started) {
        started = true;
        const worker = this;
        const id = message.id;
        const onResponse = (event) => {
          if (event.data?.id !== id) return;
          worker.removeEventListener("message", onResponse);
          responded = true;
        };
        worker.addEventListener("message", onResponse);
        releaseReload = () => postMessage.call(worker, message, transfer);
        return;
      }
      return postMessage.call(this, message, transfer);
    };
    window.showDirectoryPicker = () => new Promise((_, reject) => {
      cancelPicker = () => reject(new DOMException("cancelled", "AbortError"));
    });
    globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__ = {
      get started() { return started; },
      get responded() { return responded; },
      releaseReload() { releaseReload(); },
      cancelPicker() { cancelPicker(); },
      restore() {
        Worker.prototype.postMessage = postMessage;
        window.showDirectoryPicker = picker;
      },
    };
  });
  http.setExtensionSource('PATCH("HTTP project", "Hot reloaded extension")\n@EXTENSION\nRETURN\n');
  await page.waitForFunction(() => globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__.started);
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.evaluate(() => globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__.releaseReload());
  await page.waitForFunction(() => globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__.responded);
  await page.evaluate(() => globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__.cancelPicker());
  await page.waitForFunction(() =>
    ["Waiting input", "Hot reload applied"].includes(document.querySelector("#status")?.textContent ?? "") &&
    document.querySelector("#command-input")?.disabled === false,
  );
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-source-btn").click();
  await page.waitForFunction(
    (text) => document.querySelector("#editor-source")?.value.includes(text),
    "Hot reloaded extension",
    { timeout: 5_000 },
  );
  assert.match(await page.locator("#editor-source").inputValue(), /Hot reloaded extension/);
  await page.locator("#close-editor").click();
  await page.evaluate(() => globalThis.__BRERA_HOT_RELOAD_SELECTION_FIXTURE__.restore());
  assert.equal(await page.locator("#select-extension-label").textContent(), "2 extensions (pending)");
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#open-settings").click();
  await page.reload();
  http.holdPrelaunchFont();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/prelaunch-resource/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await http.waitPrelaunchFontStarted();
  http.setPrelaunchFont(Buffer.from([2]));
  http.releasePrelaunchFont();
  await waitForStatus(page, "Waiting input");
  await page.evaluate(() => {
    globalThis.__BRERA_PRELAUNCH_RESOURCE_RELOADED__ = false;
    new MutationObserver(() => {
      if (document.querySelector("#status")?.textContent === "Resources reloaded") {
        globalThis.__BRERA_PRELAUNCH_RESOURCE_RELOADED__ = true;
      }
    }).observe(document.querySelector("#status"), { childList: true, subtree: true });
  });
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  await page.waitForFunction(() => globalThis.__BRERA_PRELAUNCH_RESOURCE_RELOADED__);
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#open-settings").click();
  await page.reload();
  await page.locator("#select-extension-mode-url").click();
  await page.locator("#extension-url").fill("https://fixture.invalid/extension-collection/");
  await page.locator("#apply-extension-url").click();
  await waitForStatus(page, "Extension ready: 2 extensions");
  assert.equal(await page.locator("#select-extension-label").textContent(), "2 extensions");
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/game/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.locator("#extension-report").waitFor();
  assert.match(await page.locator("#extension-report").textContent(), /PATCH\.ERB/i);
  await page.locator("#extension-continue").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await gameOutput(page), "Collected extension project");
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  http.setCollectionRootManifest('{"apiVersion":1,"id":"collection-root","name":"Collection root"}');
  await waitForNotice(page, "Hot reload requires project reselect");
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#open-settings").click();
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/primitive/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.evaluate(() => {
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "A",
        code: "KeyA",
        keyCode: 65,
        shiftKey: true,
        bubbles: true,
      }),
    );
  });
  await waitForStatus(page, "Stopped");
  assert.equal(await gameOutput(page), "3|65|65601");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/primitive-buffer/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.evaluate(() => {
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "B",
        code: "KeyB",
        keyCode: 66,
        bubbles: true,
      }),
    );
  });
  await waitForStatus(page, "Stopped");
  assert.equal(await gameOutput(page), "3|66|66");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/focus-preserve/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  const firstFocusGeneration = await page.locator("#status").getAttribute("data-input-generation");
  assert.ok(firstFocusGeneration);
  await page.locator("#open-settings").click();
  await page.locator("#setting-max-console-lines").focus();
  await page.evaluate(() => {
    const command = document.querySelector("#command-input");
    const form = document.querySelector("#input-line");
    command.value = "0";
    form.requestSubmit();
  });
  await page.waitForFunction(
    (generation) => {
      const value = document.querySelector("#status")?.getAttribute("data-input-generation");
      return Boolean(value && value !== generation);
    },
    firstFocusGeneration,
  );
  assert.equal(await page.evaluate(() => document.activeElement?.id), "setting-max-console-lines");
  const secondFocusGeneration = await page.locator("#status").getAttribute("data-input-generation");
  assert.ok(secondFocusGeneration);
  await page.locator("#open-settings").focus();
  await page.evaluate(() => {
    const command = document.querySelector("#command-input");
    const form = document.querySelector("#input-line");
    command.value = "0";
    form.requestSubmit();
  });
  await page.waitForFunction(
    (generation) => {
      const value = document.querySelector("#status")?.getAttribute("data-input-generation");
      return Boolean(value && value !== generation);
    },
    secondFocusGeneration,
  );
  assert.equal(await page.evaluate(() => document.activeElement?.id), "open-settings");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/primitive-timed-stale/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#command-input").fill("7");
  await page.locator("#command-input").press("Enter");
  await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  await page.locator("#open-settings").click();
  await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  await page.locator("#open-settings").click();
  await page.evaluate(() => {
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "C",
        code: "KeyC",
        keyCode: 67,
        bubbles: true,
      }),
    );
  });
  await waitForStatus(page, "Stopped");
  assert.match(await gameOutput(page), /^Remaining \d+\.\d\n7\n3\|67\|67$/u);
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/primitive-stale/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.locator("#command-input").fill("7");
  await page.locator("#command-input").press("Enter");
  await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(await page.locator("#status").textContent(), "Waiting input");
  await page.evaluate(() => {
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "B",
        code: "KeyB",
        keyCode: 66,
        bubbles: true,
      }),
    );
  });
  await waitForStatus(page, "Stopped");
  assert.equal(await gameOutput(page), "7\n3|66|66");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/textbox/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await gameOutput(page), "seed");
  assert.equal(await page.locator("#command-input").inputValue(), "");
  await page.locator("#input-toggle").click();
  assert.equal(await page.locator("#command-input").isHidden(), true);
  await page.locator("#input-toggle").click();
  const [consoleBox, inputBox] = await Promise.all([
    page.locator("#console").boundingBox(),
    page.locator("#command-input").boundingBox(),
  ]);
  assert.ok(consoleBox && inputBox);
  assert.ok(Math.abs(inputBox.x - (consoleBox.x + 10)) < 1);
  assert.ok(Math.abs(inputBox.width - 200) < 1);
  assert.ok(Math.abs(inputBox.y + inputBox.height - (consoleBox.y + consoleBox.height - 5)) < 1);
  await page.locator("#command-input").fill("typed");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  assert.equal(await gameOutput(page), "seed\ntyped\ntyped");
  assert.equal(await page.locator("#command-input").evaluate((element) => element.style.position), "");
  await page.reload();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/background/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(
    await page
      .locator("#console")
      .evaluate((element) => element.classList.contains("has-background-images")),
    true,
  );
  const backgroundPixel = await page.locator("#console-background").evaluate((canvas) => {
    const context = canvas.getContext("2d");
    return [...context.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data];
  });
  assert.ok(backgroundPixel[0] > 240);
  assert.ok(backgroundPixel[1] < 10);
  assert.ok(backgroundPixel[2] < 10);
  assert.ok(backgroundPixel[3] >= 126 && backgroundPixel[3] <= 129);
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  http.setBackgroundPixel(0, 0, 255);
  await waitForStatus(page, "Resources reloaded");
  const reloadedBackgroundPixel = await page.locator("#console-background").evaluate((canvas) => {
    const context = canvas.getContext("2d");
    return [...context.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data];
  });
  assert.ok(reloadedBackgroundPixel[0] < 10);
  assert.ok(reloadedBackgroundPixel[1] < 10);
  assert.ok(reloadedBackgroundPixel[2] > 240);
  assert.ok(reloadedBackgroundPixel[3] >= 126 && reloadedBackgroundPixel[3] <= 129);
  http.setBackgroundPixel(0, 255, 0);
  http.setBackgroundSource(
    "#DIM HOT_RELOAD_LAYOUT_CHANGE\n@SYSTEM_TITLE\nSETBGIMAGE BG, 5, 128\nINPUT\nRETURN\n",
  );
  await waitForNotice(page, "Hot reload requires restart");
  const rejectedBackgroundPixel = await page.locator("#console-background").evaluate((canvas) => {
    const context = canvas.getContext("2d");
    return [...context.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data];
  });
  assert.ok(rejectedBackgroundPixel[0] < 10);
  assert.ok(rejectedBackgroundPixel[1] < 10);
  assert.ok(rejectedBackgroundPixel[2] > 240);
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#open-settings").click();
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await waitForStatus(page, "Stopped");
  assert.equal(
    await page
      .locator("#console")
      .evaluate((element) => element.classList.contains("has-background-images")),
    false,
  );
  assert.equal(
    await page.locator("#console-background").evaluate((canvas) => {
      const context = canvas.getContext("2d");
      return context.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data[3];
    }),
    0,
  );
  await page.reload();
  http.holdBackground();
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://fixture.invalid/background/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await http.waitBackgroundStarted();
  http.holdSource();
  await page.locator("#source-url").evaluate((element) => {
    element.value = "https://fixture.invalid/focus-preserve/";
  });
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await startStagedProject(page);
  await http.waitSourceStarted();
  http.releaseBackground();
  await page.waitForTimeout(100);
  assert.match(await page.locator("#status").textContent(), /^Scanning project/);
  assert.equal(
    await page.locator("#console").evaluate((element) => element.classList.contains("has-background-images")),
    false,
  );
  http.releaseSource();
  await waitForStatus(page, "Waiting input");
  await page.reload();
  const dav = await installWebDavFixture(page);
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://dav.invalid/game/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  assert.equal(await gameOutput(page), "WebDAV project");
  await page.locator("#quick-save").click();
  await waitForNotice(page, "Quick saved (project)");
  assert.deepEqual(await dav(), ["MKCOL /game/sav/", "PUT /game/sav/brera_quick.brq"]);
  const lifecycle = await withDeadline(page.evaluate(async () => {
    const waitForRuntime = async (runtime, label, state, action) => {
      let timer;
      try {
        return await Promise.race([
          action(),
          new Promise((_, reject) => {
            timer = setTimeout(() => reject(new Error(`${label} timed out; last event: ${state()}`)), 30_000);
          }),
        ]);
      } catch (error) {
        try { runtime.dispose(); } catch {}
        throw error;
      } finally {
        clearTimeout(timer);
      }
    };
    const deferred = () => {
      let resolve;
      return { promise: new Promise((done) => { resolve = done; }), resolve };
    };
    const oldRead = deferred();
    const newRead = deferred();
    let nextInput;
    let lastEvent = "none";
    const waiting = new Promise((resolve) => { nextInput = resolve; });
    const runtime = await globalThis.Brera.createRuntime({
      onEvent(event) {
        lastEvent = event.type;
        if (event.type === "needInput") nextInput();
      },
      host: {
        readFile(path) {
          return path === "old" ? oldRead.promise : newRead.promise;
        },
      },
    });
    const bundle = (path) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/RACE.ERB",
        layer: 0,
        text: `#DIM VALUE\n@SYSTEM_TITLE\nVALUE = EXISTFILE(\"${path}\")\nINPUT\nRETURN\n`,
      }],
    });
    await waitForRuntime(runtime, "replacement input", () => lastEvent, async () => {
      await runtime.load(bundle("old"));
      await runtime.start();
      await runtime.stop();
      await runtime.load(bundle("new"));
      await runtime.start();
      oldRead.resolve(null);
      newRead.resolve(new Uint8Array([1]));
      await waiting;
    });
    const value = (await runtime.inspect()).variables.get("VALUE");
    runtime.dispose();

    let firstOutput;
    const output = new Promise((resolve) => { firstOutput = resolve; });
    const stopped = await globalThis.Brera.createRuntime({
      onEvent(event) {
        lastEvent = event.type;
        if (event.type === "outputBatch") firstOutput();
      },
    });
    await stopped.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/STOP.ERB",
        layer: 0,
        text: "@SYSTEM_TITLE\nWHILE 1\nPRINTL x\nWEND\n",
      }],
    });
    const stopResult = await waitForRuntime(stopped, "output and stop", () => lastEvent, async () => {
      const running = stopped.start().then(() => "resolved", (error) => error.message);
      await output;
      await stopped.stop();
      return running;
    });
    stopped.dispose();
    return { value, stopResult };
  }), "runtime lifecycle", 90_000);
  assert.deepEqual(lifecycle.value, { type: "int", value: 1 });
  assert.equal(lifecycle.stopResult, "resolved");
  console.log("runtime ok");
} finally {
  if (fixtureServer) await new Promise((resolve) => fixtureServer.close(resolve));
  await browser.close();
}

async function withDeadline(promise, label, timeoutMs) {
  let timer;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`${label} exceeded ${timeoutMs} ms`)), timeoutMs);
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

async function installHttpFixture(page) {
  const prelaunchBaselineRequests = 2;
  let extensionSource = 'PATCH("HTTP project", "Extended project")\n@EXTENSION\nRETURN\n';
  let collectionRootManifest = null;
  let backgroundSource =
    "@SYSTEM_TITLE\nSETBGIMAGE BG, 5, 128\nINPUT\nREMOVEBGIMAGE BG\nSETBGIMAGE MISSING\nCLEARBGIMAGE\nRETURN\n";
  let backgroundBitmap = Buffer.from(
    "Qk06AAAAAAAAADYAAAAoAAAAAQAAAAEAAAABABgAAAAAAAQAAAAAAAAAAAAAAAAAAAAAAAAAAAD/AA==",
    "base64",
  );
  let backgroundStarted = false;
  let resolveBackgroundStarted = () => {};
  let backgroundStartedPromise = Promise.resolve();
  let releaseBackground = () => {};
  let backgroundGate = Promise.resolve();
  let sourceStarted = false;
  let resolveSourceStarted = () => {};
  let sourceStartedPromise = Promise.resolve();
  let releaseSource = () => {};
  let sourceGate = Promise.resolve();
  let prelaunchFont = Buffer.from([1]);
  let prelaunchFontReads = 0;
  let resolvePrelaunchFontStarted = () => {};
  let prelaunchFontStartedPromise = Promise.resolve();
  let releasePrelaunchFont = () => {};
  let prelaunchFontGate = Promise.resolve();
  await page.route("https://fixture.invalid/**", async (route) => {
    const request = route.request();
    const headers = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET, PROPFIND",
      "access-control-allow-headers": "Depth",
    };
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({ status: 405, headers });
      return;
    }
    const path = new URL(request.url()).pathname;
    let prelaunchFontResponse = null;
    if (path === "/background/resources/bg.bmp") {
      backgroundStarted = true;
      resolveBackgroundStarted();
      await backgroundGate;
    }
    if (path === "/focus-preserve/TEST.ERB") {
      sourceStarted = true;
      resolveSourceStarted();
      await sourceGate;
    }
    if (path === "/prelaunch-resource/font/hold.ttf") {
      prelaunchFontResponse = prelaunchFont;
      prelaunchFontReads += 1;
      if (prelaunchFontReads === prelaunchBaselineRequests + 1) {
        resolvePrelaunchFontStarted();
        await prelaunchFontGate;
      }
    }
    const bodies = {
      "/game/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/game/TEST.ERB": "@SYSTEM_TITLE\nPRINTL HTTP project\nINPUT\nRETURN\n",
      "/game/GAMEBASE.CSV": "コード,54321\nバージョン,1\nタイトル,HTTP fixture\n",
      "/surface/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/surface/TEST.ERB":
        "@SYSTEM_TITLE\nSETBGCOLOR 0x010203\nINPUT\nRESETBGCOLOR\nINPUT\nRETURN\n",
      "/surface/GAMEBASE.CSV":
        "コード,54326\nバージョン,1\nタイトル,Surface color fixture\n",
      "/silent/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/silent/TEST.ERB": "@SYSTEM_TITLE\nWHILE 1\nWEND\n",
      "/primitive/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/primitive/TEST.ERB":
        "@SYSTEM_TITLE\nINPUTMOUSEKEY\nPRINTFORML {RESULT:0}|{RESULT:1}|{RESULT:2}\nRETURN\n",
      "/primitive/GAMEBASE.CSV":
        "コード,54322\nバージョン,1\nタイトル,Primitive input fixture\n",
      "/primitive-buffer/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/primitive-buffer/TEST.ERB":
        "@SYSTEM_TITLE\nTWAIT 750, 1\nINPUTMOUSEKEY 15\nPRINTFORML {RESULT:0}|{RESULT:1}|{RESULT:2}\nRETURN\n",
      "/primitive-buffer/GAMEBASE.CSV":
        "コード,54325\nバージョン,1\nタイトル,Buffered primitive input fixture\n",
      "/primitive-stale/":
        '<a href="ERB/">ERB</a><a href="CSV/">CSV</a>',
      "/primitive-stale/ERB/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/primitive-stale/ERB/TEST.ERB":
        "@SYSTEM_TITLE\nINPUT\nINPUTMOUSEKEY\nPRINTFORML {RESULT:0}|{RESULT:1}|{RESULT:2}\nRETURN\n",
      "/primitive-stale/CSV/": '<a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/primitive-stale/CSV/GAMEBASE.CSV":
        "コード,54326\nバージョン,1\nタイトル,Stale primitive input fixture\n",
      "/primitive-timed-stale/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/primitive-timed-stale/TEST.ERB":
        "@SYSTEM_TITLE\nTINPUT 5000, 0\nINPUTMOUSEKEY\nPRINTFORML {RESULT:0}|{RESULT:1}|{RESULT:2}\nRETURN\n",
      "/primitive-timed-stale/GAMEBASE.CSV":
        "コード,54327\nバージョン,1\nタイトル,Timed stale primitive input fixture\n",
      "/focus-preserve/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/focus-preserve/TEST.ERB": "@SYSTEM_TITLE\nINPUT\nINPUT\nINPUT\nRETURN\n",
      "/focus-preserve/GAMEBASE.CSV":
        "コード,54328\nバージョン,1\nタイトル,Focus preserve fixture\n",
      "/textbox/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a>',
      "/textbox/TEST.ERB":
        '@SYSTEM_TITLE\nLOCAL = MOVETEXTBOX(10, 5, 200)\nSETTEXTBOX "seed"\nPRINTSL GETTEXTBOX()\nCLEARTEXTBOX\nINPUTS\nPRINTSL RESULTS\nRETURN\n',
      "/textbox/GAMEBASE.CSV":
        "コード,54323\nバージョン,1\nタイトル,Text box fixture\n",
      "/background/":
        '<a href="TEST.ERB">TEST.ERB</a><a href="GAMEBASE.CSV">GAMEBASE.CSV</a><a href="resources/">resources/</a>',
      "/background/TEST.ERB": backgroundSource,
      "/background/GAMEBASE.CSV":
        "コード,54324\nバージョン,1\nタイトル,Background fixture\n",
      "/background/resources/":
        '<a href="resources.csv">resources.csv</a><a href="bg.bmp">bg.bmp</a>',
      "/background/resources/resources.csv": "BG,bg.bmp\n",
      "/background/resources/bg.bmp": backgroundBitmap,
      "/prelaunch-resource/": '<a href="TEST.ERB">TEST.ERB</a><a href="font/">font/</a>',
      "/prelaunch-resource/TEST.ERB": "@SYSTEM_TITLE\nINPUT\nRETURN\n",
      "/prelaunch-resource/font/": '<a href="hold.ttf">hold.ttf</a>',
      "/prelaunch-resource/font/hold.ttf": prelaunchFontResponse ?? prelaunchFont,
      "/extension/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension/extension.json":
        '{"apiVersion":1,"id":"http-patch","name":"HTTP patch"}',
      "/extension/PATCH.ERB":
        extensionSource,
      "/extension-b/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension-b/extension.json":
        '{"apiVersion":1,"id":"http-patch-b","name":"HTTP patch B"}',
      "/extension-b/PATCH.ERB":
        'PATCH("HTTP project", "Second extension project")\n@EXTENSION_B\nRETURN\n',
      "/extension-collection/":
        '<a href="first/">first/</a><a href="second/">second/</a>',
      "/extension-collection/first/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension-collection/first/extension.json":
        '{"apiVersion":1,"id":"a-first","name":"First extension"}',
      "/extension-collection/first/PATCH.ERB":
        'PATCH("HTTP project", "First extension project")\n@EXTENSION_FIRST\nRETURN\n',
      "/extension-collection/second/":
        '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension-collection/second/extension.json":
        '{"apiVersion":1,"id":"b-second","name":"Second extension"}',
      "/extension-collection/second/PATCH.ERB":
        'PATCH("First extension project", "Collected extension project")\n@EXTENSION_SECOND\nRETURN\n',
    };
    const body = path === "/extension-collection/extension.json"
      ? (collectionRootManifest ?? undefined)
      : bodies[path];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers,
      contentType: path.endsWith("/")
        ? "text/html"
        : path.endsWith(".bmp")
          ? "image/bmp"
          : "text/plain",
      body: body ?? "",
    });
  });
  return {
    holdBackground() {
      backgroundStarted = false;
      backgroundStartedPromise = new Promise((resolve) => { resolveBackgroundStarted = resolve; });
      backgroundGate = new Promise((resolve) => { releaseBackground = resolve; });
    },
    waitBackgroundStarted() { return backgroundStartedPromise; },
    get backgroundStarted() { return backgroundStarted; },
    releaseBackground() { releaseBackground(); },
    holdSource() {
      sourceStarted = false;
      sourceStartedPromise = new Promise((resolve) => { resolveSourceStarted = resolve; });
      sourceGate = new Promise((resolve) => { releaseSource = resolve; });
    },
    waitSourceStarted() { return sourceStartedPromise; },
    get sourceStarted() { return sourceStarted; },
    releaseSource() { releaseSource(); },
    holdPrelaunchFont() {
      prelaunchFontReads = 0;
      prelaunchFontStartedPromise = new Promise((resolve) => { resolvePrelaunchFontStarted = resolve; });
      prelaunchFontGate = new Promise((resolve) => { releasePrelaunchFont = resolve; });
    },
    waitPrelaunchFontStarted() {
      return new Promise((resolve, reject) => {
        const timeout = setTimeout(() => {
          reject(new Error(`prelaunch font request barrier timed out after ${prelaunchFontReads} reads`));
        }, 10_000);
        prelaunchFontStartedPromise.then(() => {
          clearTimeout(timeout);
          resolve();
        }, (error) => {
          clearTimeout(timeout);
          reject(error);
        });
      });
    },
    releasePrelaunchFont() { releasePrelaunchFont(); },
    setPrelaunchFont(data) { prelaunchFont = data; },
    setBackgroundPixel(red, green, blue) {
      backgroundBitmap = Buffer.from(backgroundBitmap);
      backgroundBitmap[54] = blue;
      backgroundBitmap[55] = green;
      backgroundBitmap[56] = red;
    },
    setBackgroundSource(source) { backgroundSource = source; },
    setExtensionSource(source) { extensionSource = source; },
    setCollectionRootManifest(source) { collectionRootManifest = source; },
  };
}

async function installWebDavFixture(page) {
  const writes = [];
  const stored = new Map();
  let revision = 0;
  await page.route("https://dav.invalid/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const headers = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET, PROPFIND, MKCOL, PUT",
      "access-control-allow-headers": "Depth, Content-Type, If-Match, If-None-Match",
      "access-control-expose-headers": "ETag",
    };
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({
        status: 207,
        headers,
        contentType: "application/xml",
        body: `<?xml version="1.0"?>
          <d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/game/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/game/TEST.ERB</d:href><d:propstat><d:prop><d:resourcetype/></d:prop></d:propstat></d:response>
            <d:response><d:href>/game/GAMEBASE.CSV</d:href><d:propstat><d:prop><d:resourcetype/></d:prop></d:propstat></d:response>
          </d:multistatus>`,
      });
      return;
    }
    if (request.method() === "PUT") {
      const previous = stored.get(url.pathname);
      const conditions = request.headers();
      if ((conditions["if-none-match"] === "*" && previous) ||
          (conditions["if-match"] && conditions["if-match"] !== previous?.etag)) {
        await route.fulfill({ status: 412, headers });
        return;
      }
      const etag = `"revision-${++revision}"`;
      stored.set(url.pathname, { data: request.postDataBuffer() ?? Buffer.alloc(0), etag });
      writes.push(`PUT ${url.pathname}`);
      await route.fulfill({ status: 204, headers: { ...headers, etag } });
      return;
    }
    if (request.method() === "MKCOL") {
      writes.push(`${request.method()} ${url.pathname}`);
      await route.fulfill({ status: 201, headers });
      return;
    }
    const saved = stored.get(url.pathname);
    if (saved) {
      const unchanged = request.headers()["if-none-match"] === saved.etag;
      await route.fulfill({ status: unchanged ? 304 : 200, headers: { ...headers, etag: saved.etag }, body: unchanged ? "" : saved.data });
      return;
    }
    const bodies = {
      "/game/TEST.ERB": "@SYSTEM_TITLE\nPRINTL WebDAV project\nINPUT\nRETURN\n",
      "/game/GAMEBASE.CSV": "コード,65432\nバージョン,1\nタイトル,WebDAV fixture\n",
    };
    const body = bodies[url.pathname];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers,
      contentType: "text/plain",
      body: body ?? "",
    });
  });
  return async () => writes;
}

async function installQuickFixture(page, delayed = false) {
  await page.evaluate((delayProject) => {
    const fixtureFile = (parts, name) => new File(parts, name, { lastModified: 1 });
    let releaseProject;
    const projectReady = delayProject
      ? new Promise((resolve) => { releaseProject = resolve; })
      : Promise.resolve();
    globalThis.__BRERA_RELEASE_PROJECT__ = () => releaseProject?.();
    const source =
      '@SYSTEM_TITLE\nPRINTSL GETDISPLAYLINE(0)\nADDDEFCHARA\nADDCHARA 1\nPRINTVL CHARANUM\nPRINTSL NAME:1\nPRINTVL GAMEBASE_VERSION\nPRINTVL [[fixture-version]]\nPRINTSL ABLNAME:0\nABL:1 = 5\nPRINTVL ABL:1\nPRINTSL MONEYSTR(12)\nPRINTVL GETEXPLV(7, 2)\nPRINTSL DRAWLINESTR\nDRAWLINE\nX = 1\nPRINTBUTTON "Pick", 7\nINPUT\nX = RESULT\nPRINTVL X\nRETURN\n';
    const file = {
      kind: "file",
      name: "TEST.ERB",
      async getFile() {
        await projectReady;
        return fixtureFile([source], "TEST.ERB");
      },
    };
    const root = {
      kind: "directory",
      name: "v2-quick-fixture",
      async getFileHandle(name) {
        for await (const [entryName, handle] of this.entries()) {
          if (entryName === name && handle.kind === "file") return handle;
        }
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async *entries() {
        yield ["TEST.ERB", file];
        yield [
          "emuera.config",
          {
            kind: "file",
            name: "emuera.config",
            async getFile() {
              return fixtureFile(
                ["_Rename.csvを利用する:YES\n内部で使用する東アジア言語:KOREAN\nWindow width:640\nWindow height:360\nFont size:16\nLine height:20\nFont name:Brera Era Mono\nText color:255,255,255\n"],
                "emuera.config",
              );
            },
          },
        ];
        yield [
          "GAMEBASE.CSV",
          {
            kind: "file",
            name: "GAMEBASE.CSV",
            async getFile() {
              return fixtureFile(
                [
                  "コード,12345\nバージョン,321\nタイトル,Brera fixture\n" +
                    "作者,Brera\n製作年,2026\n",
                ],
                "GAMEBASE.CSV",
              );
            },
          },
        ];
        yield [
          "Chara0.csv",
          {
            kind: "file",
            name: "Chara0.csv",
            async getFile() {
              return fixtureFile(["NO,0\nNAME,Master\nBASE,0,2000\n"], "Chara0.csv");
            },
          },
        ];
        yield [
          "Chara1.csv",
          {
            kind: "file",
            name: "Chara1.csv",
            async getFile() {
              return fixtureFile(
                ["NO,1\nNAME,TestSubject\nBASE,0,1500\nABL,Technique,3\n"],
                "Chara1.csv",
              );
            },
          },
        ];
        yield [
          "VARIABLESIZE.CSV",
          {
            kind: "file",
            name: "VARIABLESIZE.CSV",
            async getFile() {
              return fixtureFile(["ABLNAME,2\n"], "VARIABLESIZE.CSV");
            },
          },
        ];
        yield [
          "ABL.CSV",
          {
            kind: "file",
            name: "ABL.CSV",
            async getFile() {
              return fixtureFile(['0,"C, sense"\n1,Technique\n'], "ABL.CSV");
            },
          },
        ];
        yield [
          "_Rename.CSV",
          {
            kind: "file",
            name: "_Rename.CSV",
            async getFile() {
              return fixtureFile(["654,fixture-version\n"], "_Rename.CSV");
            },
          },
        ];
        yield [
          "_Replace.CSV",
          {
            kind: "file",
            name: "_Replace.CSV",
            async getFile() {
              return fixtureFile(
                ["お金の単位,credits\n単位の位置,FALSE\n起動時簡略表示,Fixture Loading...\nDRAWLINE文字,=-\nEXPLVの初期値,0/2/8\n"],
                "_Replace.CSV",
              );
            },
          },
        ];
      },
    };
    window.showDirectoryPicker = async () => root;
  }, delayed);
}

async function installScanRevisionFixture(page) {
  await page.evaluate(() => {
    let source = '@SYSTEM_TITLE\nINPUT\nPRINTL "old"\nRETURN\n';
    let modified = 1;
    let holdRead = false;
    let released = false;
    let scanStarted = false;
    let postReleaseReads = 0;
    let releaseScan = () => {};
    let scanGate = Promise.resolve();
    const file = {
      kind: "file",
      name: "TEST.ERB",
      async getFile() {
        const snapshot = source;
        const snapshotModified = modified;
        if (holdRead) {
          holdRead = false;
          scanStarted = true;
          await scanGate;
          return new File([snapshot], "TEST.ERB", { lastModified: snapshotModified });
        }
        if (released) postReleaseReads += 1;
        return new File([source], "TEST.ERB", { lastModified: modified });
      },
      async createWritable() {
        return {
          async write(data) {
            source = new TextDecoder().decode(
              data instanceof ArrayBuffer ? new Uint8Array(data) : data,
            );
            modified += 1;
          },
          async close() {},
        };
      },
    };
    const root = {
      kind: "directory",
      name: "scan-revision-fixture",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async *entries() {
        yield [file.name, file];
      },
    };
    globalThis.__BRERA_SCAN_REVISION_FIXTURE__ = {
      hold() {
        holdRead = true;
        scanStarted = false;
        released = false;
        scanGate = new Promise((resolve) => {
          releaseScan = resolve;
        });
      },
      release() {
        released = true;
        releaseScan();
      },
      state() {
        return { scanStarted, postReleaseReads, source };
      },
    };
    window.showDirectoryPicker = async () => root;
  });
}

async function installCompileProgressFixture(page) {
  await page.evaluate(() => {
    let compileStarted = false;
    new MutationObserver(() => {
      if (document.querySelector("#status")?.textContent?.startsWith("Compiling")) {
        compileStarted = true;
      }
    }).observe(document.querySelector("#status"), { childList: true, subtree: true });
    let releaseScan = () => {};
    const scanGate = new Promise((resolve) => {
      releaseScan = resolve;
    });
    const source = (name, text, delay = null) => ({
      kind: "file",
      name,
      async getFile() {
        if (delay) {
          scanStarted = true;
          await delay;
        }
        return new File([text], name, { lastModified: 1 });
      },
    });
    const firstFiles = Array.from({ length: 320 }, (_, index) =>
      source(
        `SOURCE_${String(index).padStart(3, "0")}.ERB`,
        index === 0
          ? "@SYSTEM_TITLE\nINPUT\nRETURN\n"
          : `@FUNCTION COMPILE_${index}\nRETURN\n`,
      ),
    );
    const secondFiles = [
      source("NEXT.ERB", "@SYSTEM_TITLE\nINPUT\nRETURN\n", scanGate),
    ];
    const root = (name, files) => ({
      kind: "directory",
      name,
      async getFileHandle(path) {
        const file = files.find((entry) => entry.name === path);
        if (!file) throw new DOMException(`${path} not found`, "NotFoundError");
        return file;
      },
      async getDirectoryHandle(path) {
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async *entries() {
        for (const file of files) yield [file.name, file];
      },
    });
    let scanStarted = false;
    const roots = [
      root("compile-progress-a", firstFiles),
      root("compile-progress-b", secondFiles),
    ];
    globalThis.__BRERA_COMPILE_PROGRESS_FIXTURE__ = {
      get compileStarted() {
        return compileStarted;
      },
      get scanStarted() {
        return scanStarted;
      },
      release() {
        releaseScan();
      },
    };
    window.showDirectoryPicker = async () => roots.shift();
  });
}

async function installStaleUiFixture(page) {
  await page.evaluate(() => {
    let resolveScan = () => {};
    const scanGate = new Promise((resolve) => {
      resolveScan = resolve;
    });
    const source = (name, text, gate = null) => ({
      kind: "file",
      name,
      async getFile() {
        if (gate) {
          scanStarted = true;
          await gate;
        }
        return new File([text], name, { lastModified: 1 });
      },
    });
    let scanStarted = false;
    const first = [source("FIRST.ERB", "@SYSTEM_TITLE\nTWAIT 500, 1\nINPUT\nRETURN\n")];
    const second = [
      source("SECOND.ERB", "@SYSTEM_TITLE\nINPUT\nRETURN\n", scanGate),
    ];
    const root = (name, files) => ({
      kind: "directory",
      name,
      async getFileHandle(path) {
        const file = files.find((entry) => entry.name === path);
        if (!file) throw new DOMException(`${path} not found`, "NotFoundError");
        return file;
      },
      async getDirectoryHandle(path) {
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async *entries() {
        for (const file of files) yield [file.name, file];
      },
    });
    const roots = [
      root("stale-ui-a", first),
      root("stale-ui-b", second),
    ];
    globalThis.__BRERA_STALE_UI_FIXTURE__ = {
      scanStarted: false,
      clipboard: Promise.resolve(),
      resolveClipboard() {},
      releaseScan() {
        resolveScan();
      },
    };
    Object.defineProperty(globalThis.__BRERA_STALE_UI_FIXTURE__, "scanStarted", {
      get: () => scanStarted,
    });
    window.showDirectoryPicker = async () => roots.shift();
  });
}

async function installProjectPickerGateFixture(page) {
  await page.evaluate(() => {
    const root = (name, empty = false, source = "@SYSTEM_TITLE\nINPUT\nRETURN\n") => {
      const file = {
        kind: "file",
        name: "TEST.ERB",
        async getFile() {
          return new File([source], this.name, { lastModified: 1 });
        },
      };
      return {
        kind: "directory",
        name,
        async getFileHandle(path) {
          if (!empty && path === file.name) return file;
          throw new DOMException(`${path} not found`, "NotFoundError");
        },
        async getDirectoryHandle(path) {
          throw new DOMException(`${path} not found`, "NotFoundError");
        },
        async *entries() {
          if (!empty) yield [file.name, file];
        },
      };
    };
    let started = 0;
    let release = () => {};
    let cancel = () => {};
    let fail = () => {};
    let compileFail = () => {};
    let picks = 0;
    globalThis.__BRERA_PROJECT_PICKER_GATE_FIXTURE__ = {
      get started() {
        return started;
      },
      release() {
        release();
      },
      cancel() {
        cancel();
      },
      fail() {
        fail();
      },
      compileFail() {
        compileFail();
      },
    };
    window.showDirectoryPicker = async () => {
      picks += 1;
      if (picks === 1) return root("picker-gate-a");
      started += 1;
      return new Promise((resolve, reject) => {
        release = () => resolve(root(`picker-gate-${picks}`));
        fail = () => resolve(root(`picker-gate-empty-${picks}`, true));
        compileFail = () => resolve(root(
          `picker-gate-invalid-${picks}`,
          false,
          "#FUNCTION\n@SYSTEM_TITLE\nRETURN\n",
        ));
        cancel = () => reject(new DOMException("cancelled", "AbortError"));
      });
    };
  });
}

async function installHotkeyPickerGateFixture(page) {
  await page.evaluate(() => {
    const file = (name, source) => ({
      kind: "file",
      name,
      async getFile() {
        return new File([source], name, { lastModified: 1 });
      },
    });
    const files = [
      file("TEST.ERB", "@SYSTEM_TITLE\nINPUT\nPRINTVL RESULT\nRETURN\n"),
      file("HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN 7\n"),
    ];
    const root = {
      kind: "directory",
      name: "hotkey-picker-gate",
      async getFileHandle(path) {
        const entry = files.find((candidate) => candidate.name === path);
        if (entry) return entry;
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async getDirectoryHandle(path) {
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async *entries() {
        for (const entry of files) yield [entry.name, entry];
      },
    };
    let picks = 0;
    let pickerStarted = false;
    let cancelPicker = () => {};
    let workerGate = null;
    window.showDirectoryPicker = () => {
      picks += 1;
      if (picks === 1) return Promise.resolve(root);
      pickerStarted = true;
      return new Promise((_, reject) => {
        cancelPicker = () => reject(new DOMException("cancelled", "AbortError"));
      });
    };
    globalThis.__BRERA_HOTKEY_SELECTION_FIXTURE__ = {
      get pickerStarted() { return pickerStarted; },
      get workerStarted() { return workerGate?.started ?? false; },
      get workerResponded() { return workerGate?.responded ?? false; },
      installWorkerGate(gate) { workerGate = gate; },
      releaseHotkey() { workerGate?.release(); },
      restoreWorker() { workerGate?.restore(); },
      cancelPicker() { cancelPicker(); },
    };
  });
}

async function installQuickWriteGateFixture(page) {
  await page.evaluate(async () => {
    let writeStarted = false;
    let releaseWrite = () => {};
    const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
    let holdRead = false;
    let readStarted = false;
    let releaseRead = () => {};
    const readGate = new Promise((resolve) => { releaseRead = resolve; });
    let scanStarted = false;
    let releaseScan = () => {};
    const scanGate = new Promise((resolve) => { releaseScan = resolve; });
    let releaseScan2 = () => {};
    const scanGate2 = new Promise((resolve) => { releaseScan2 = resolve; });
    const storage = await navigator.storage.getDirectory();
    const fixture = await storage.getDirectoryHandle(`quick-gate-${crypto.randomUUID()}`, { create: true });
    const root = async (name, source) => {
      const directory = await fixture.getDirectoryHandle(name, { create: true });
      const file = await directory.getFileHandle("TEST.ERB", { create: true });
      const writable = await file.createWritable();
      await writable.write(source);
      await writable.close();
      return { directory, file };
    };
    const a = await root("quick-a", '@SYSTEM_TITLE\nPRINTL "A snapshot"\nINPUT\nPRINTL "A after"\nRETURN\n');
    const b = await root("quick-b", "@SYSTEM_TITLE\nINPUT\nRETURN\n");
    const b2 = await root("quick-b2", "@SYSTEM_TITLE\nINPUT\nRETURN\n");
    const getFile = FileSystemFileHandle.prototype.getFile;
    const createWritable = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.getFile = async function (...args) {
      if (this.name === "TEST.ERB") {
        if (await this.isSameEntry(b.file)) { scanStarted = true; await scanGate; }
        else if (await this.isSameEntry(b2.file)) { scanStarted = true; await scanGate2; }
      } else if (this.name === "brera_quick.brq" && holdRead) {
        readStarted = true;
        await readGate;
      }
      return getFile.apply(this, args);
    };
    FileSystemFileHandle.prototype.createWritable = async function (...args) {
      const writable = await createWritable.apply(this, args);
      if (this.name === "brera_quick.brq") {
        writeStarted = true;
        const close = writable.close.bind(writable);
        writable.close = async () => { await writeGate; await close(); };
      }
      return writable;
    };
    globalThis.__BRERA_QUICK_GATE_FIXTURE__ = {
      get writeStarted() { return writeStarted; },
      get readStarted() { return readStarted; },
      get scanStarted() { return scanStarted; },
      releaseWrite,
      armRead() { holdRead = true; },
      releaseRead,
      releaseScan,
      releaseScan2,
      resetScan() { scanStarted = false; },
    };
    const roots = [a.directory, b.directory, a.directory, b2.directory];
    window.showDirectoryPicker = async () => roots.shift();
  });
}

async function installEmptyFixture(page) {
  await page.evaluate(() => {
    window.showDirectoryPicker = async () => ({
      kind: "directory",
      name: "empty-fixture",
      async getFileHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async *entries() {},
    });
  });
}

async function installReplayFixture(page) {
  await page.evaluate(() => {
    const source = '@SYSTEM_TITLE\nPRINTBUTTON "Pick", 7\nINPUT\nPRINTVL RESULT\nINPUT\nPRINTVL RESULT\nRETURN\n';
    const file = {
      kind: "file",
      name: "REPLAY.ERB",
      async getFile() {
        return new File([source], "REPLAY.ERB", { lastModified: 1 });
      },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory",
      name: "v2-replay-fixture",
      async getFileHandle(name) { if (name === file.name) return file; throw new DOMException(`${name} not found`, "NotFoundError"); },
      async getDirectoryHandle(name) { throw new DOMException(`${name} not found`, "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  });
}

async function startStagedProject(page) {
  try {
    await page.waitForFunction(() => !document.querySelector("#start-project")?.disabled);
  } catch (error) {
    console.error("project selection diagnostic", await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      selection: document.querySelector("#selected-project")?.textContent,
      loading: document.querySelector(".app")?.classList.contains("loading"),
    })));
    throw error;
  }
  await page.locator("#start-project").evaluate((element) => element.click());
}

async function waitForStatus(page, expected) {
  try {
    await page.waitForFunction(
      (value) => document.querySelector("#status")?.textContent === value,
      expected,
      { timeout: 30_000 },
    );
  } catch {
    const actual = await page.locator("#status").textContent();
    const output = await page.locator("#console").innerText();
    throw new Error(
      `expected status ${JSON.stringify(expected)}, received ${JSON.stringify(actual)}; output=${JSON.stringify(output)}`,
    );
  }
}

async function gameOutput(page) {
  const lines = (await page.locator("#console").innerText()).split("\n");
  assert.equal(lines.shift(), "Now Loading...");
  return lines.join("\n");
}

async function waitForNotice(page, expected) {
  await page.waitForFunction(
    (value) => document.querySelector("#status")?.getAttribute("data-notice")?.startsWith(value),
    expected,
    { timeout: 30_000 },
  );
}
