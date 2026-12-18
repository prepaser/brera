import {
  abortRuntimeReload,
  beginRuntimeReload,
  finalizeRuntimeReload,
  hotReloadRuntime,
  pauseRuntimeForSelection,
  syncRuntimeHostVariables,
  type RuntimeController,
  type RuntimeReloadTransaction,
  type RuntimeSelectionPause,
} from "./controller.js";
import type { ResourceReloadTransaction } from "./project-types.js";
import type { CompileDiagnostic, ProgramBundle } from "./protocol.js";
import type { ResourceInventory } from "./provider.js";
import type { RuntimeHostAdapter } from "./runtime-host-adapter.js";

export class HotReloadTransaction {
  #resources: ResourceReloadTransaction | null = null;
  #backgrounds: ResourceReloadTransaction | null = null;
  #pause: RuntimeSelectionPause | null = null;
  #pending: RuntimeReloadTransaction | null = null;
  #accepted = false;

  get accepted(): boolean {
    return this.#accepted;
  }

  async prepareResources(adapter: RuntimeHostAdapter, inventory: ResourceInventory, signal: AbortSignal): Promise<boolean> {
    this.#resources = await adapter.host.prepareResourceReload(signal, inventory);
    if (!this.#resources.current()) return false;
    if (adapter.backgrounds) {
      this.#backgrounds = await adapter.backgrounds.prepareResourceReload(signal);
      if (!this.#backgrounds) return false;
    }
    return this.resourcesCurrent();
  }

  resourcesCurrent(): boolean {
    return (this.#resources?.current() ?? true) && (this.#backgrounds?.current() ?? true);
  }

  commitResources(): boolean {
    if (!this.resourcesCurrent()) return false;
    // Font registration can fail. Keep the previous background intact until it succeeds.
    if (this.#resources && !this.#resources.commit()) return false;
    this.#resources = null;
    this.#accepted = true;
    if (this.#backgrounds && !this.#backgrounds.commit()) throw new Error("background reload was superseded");
    this.#backgrounds = null;
    return true;
  }

  async apply(runtime: RuntimeController, candidate: ProgramBundle, current: () => boolean): Promise<readonly CompileDiagnostic[] | null> {
    const pause = pauseRuntimeForSelection(runtime);
    this.#pause = pause;
    pause.advanceTimeout();
    await pause.ready;
    if (!current()) return null;
    this.#pending = await beginRuntimeReload(runtime);
    if (!current()) return null;
    pause.freezeTimeout();
    let committed = false;
    const diagnostics = await hotReloadRuntime(runtime, candidate, () => {
      committed = true;
      pause.advanceTimeout();
    });
    if (!current()) return null;
    if (!committed) throw new Error("hot reload was superseded before VM commit");
    await syncRuntimeHostVariables(runtime);
    if (!current() || !this.commitResources()) return null;

    const pending = this.#pending;
    this.#pending = null;
    await finalizeRuntimeReload(pending);
    return diagnostics;
  }

  async rollback(restoreHost: () => Promise<void>): Promise<void> {
    const failures: unknown[] = [];
    for (const transaction of [this.#backgrounds, this.#resources]) {
      try { transaction?.rollback(); } catch (error) { failures.push(error); }
    }
    this.#backgrounds = null;
    this.#resources = null;
    if (this.#pending) {
      const pending = this.#pending;
      this.#pending = null;
      try {
        await abortRuntimeReload(pending);
        await restoreHost();
      } catch (error) {
        failures.push(error);
      }
    }
    if (failures.length === 1) throw failures[0];
    if (failures.length) throw new AggregateError(failures, "hot reload rollback failed");
  }

  async resume(): Promise<void> {
    await this.#pause?.resume();
  }
}
