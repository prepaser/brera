import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-async-state-");
try {
  const output = join(directory, "state.mjs");
  await build({
    stdin: {
      contents: 'export { RuntimeAsyncState } from "./web/runtime/runtime-async-state.ts"; export { waitForAsyncTask } from "./web/runtime/runtime-async.ts";',
      resolveDir: process.cwd(),
      sourcefile: "runtime-async-state-test.ts",
    },
    outfile: output, bundle: true, format: "esm", platform: "node",
  });
  const { RuntimeAsyncState, waitForAsyncTask } = await import(pathToFileURL(output));
  const waitingTask = { status: 1, waiters: new Set() };
  for (let index = 0; index < 20; index += 1) {
    assert.equal(await waitForAsyncTask(waitingTask, 1), true);
    assert.equal(waitingTask.waiters.size, 0);
  }
  const controller = new AbortController();
  const cancelled = waitForAsyncTask(waitingTask, null, controller.signal);
  assert.equal(waitingTask.waiters.size, 1);
  controller.abort(new Error("wait cancelled"));
  await assert.rejects(cancelled, /wait cancelled/);
  assert.equal(waitingTask.waiters.size, 0);
  const completed = waitForAsyncTask(waitingTask, null);
  for (const waiter of waitingTask.waiters) waiter();
  assert.equal(await completed, false);
  assert.equal(waitingTask.waiters.size, 0);
  let finish;
  let revision = 0;
  const state = new RuntimeAsyncState({
    startTask: async () => ({ status: 1, result: new Promise(resolve => { finish = resolve; }), cancel() {} }),
    isDisposed: () => false,
    lifecycleEpoch: () => 1,
    onRevision: () => { revision += 1; },
  });
  for (let index = 0; index < 12; index += 1) {
    const handle = await state.startManagedTask("VALUE", []);
    assert.equal(state.release(handle), false);
    finish({ state: "complete", value: { type: "string", value: "x".repeat(1024 * 1024) } });
    const result = await state.wait(handle, null);
    assert.equal(result.value.value.length, 1024 * 1024);
    assert.equal((await state.wait(handle, null)).value.value.length, 1024 * 1024);
    const before = revision;
    assert.equal(state.release(handle), true);
    assert.equal(revision, before + 1);
    assert.throws(() => state.status(handle), /does not exist/);
  }
  assert.deepEqual(state.snapshotState().snapshot.tasks, []);
  const tasks = [];
  const terminal = new RuntimeAsyncState({
    startTask: async () => {
      let finish;
      const result = new Promise(resolve => { finish = resolve; });
      const task = { status: 1, result, cancelled: false, cancel() { this.cancelled = true; } };
      tasks.push({ task, finish });
      return task;
    },
    isDisposed: () => false,
    lifecycleEpoch: () => 1,
    onRevision() {},
  });
  await terminal.startManagedTask("MANAGED", []);
  await terminal.startTrackedTask("DIRECT", []);
  let drained = false;
  const drain = terminal.cancelManagedAndWait().then(() => { drained = true; });
  assert.equal(tasks[0].task.cancelled, true);
  assert.equal(tasks[1].task.cancelled, false);
  await Promise.resolve();
  assert.equal(drained, false);
  tasks[0].finish({ state: "cancelled" });
  await drain;
  assert.equal(terminal.hasManagedTasks(), false);
  assert.equal(terminal.hasDirectTasks(), true);
  tasks[1].finish({ state: "complete", value: { type: "integer", value: 1n } });
  await tasks[1].task.result;
  console.log("async task release ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
