import type { RuntimeController } from "./controller.js";
import { abortRuntimeReload, beginRuntimeReload, failRuntimeReloadRollback, finalizeRuntimeReload, hotReloadRuntime, pauseRuntimeForSelection } from "./controller.js";
import type { CompileDiagnostic, ProgramBundle, ProgramSource } from "./protocol.js";
import { applySourceEdits, indexSourceIdentities } from "./editor-source-identity.js";
import { abortableHostWait } from "./runtime-helpers.js";

import { bundleSources, cloneBundle, cloneSources } from "./editor-source-helpers.js";
import type {
  EditorSourceTarget as SourceOperationTarget,
  SourceOperationWorkspace,
} from "./editor-source-types.js";
export type {
  EditorSourceTarget as SourceOperationTarget,
  SourceOperationWorkspace,
} from "./editor-source-types.js";

export interface SourceOperationRequest {
  readonly runtime: RuntimeController;
  readonly bundle: ProgramBundle;
  readonly workspace: SourceOperationWorkspace | null;
  readonly rawSources: readonly ProgramSource[];
  readonly rawMode: boolean;
  readonly rawOnly: boolean;
  readonly sourceIndex: number;
  readonly memorySourceIndex: number;
  readonly editedText: string;
  readonly temporaryEdits: ReadonlyMap<string, string>;
  readonly target: SourceOperationTarget | undefined;
  readonly debugMode: boolean | undefined;
  readonly signal: AbortSignal;
  readonly isOwner: () => boolean;
  readonly isCurrent: () => boolean;
}

export interface SourceOperationResult {
  readonly candidate: ProgramBundle;
  readonly rawSources: ProgramSource[];
  readonly memorySources: ProgramSource[];
  readonly diagnostics: readonly CompileDiagnostic[];
  readonly stale: boolean;
  readonly committed: boolean;
}

export async function executeSourceOperation(
  request: SourceOperationRequest,
): Promise<SourceOperationResult> {
  const {
    runtime,
    bundle,
    workspace,
    rawSources: currentRawSources,
    rawMode,
    rawOnly,
    sourceIndex,
    memorySourceIndex,
    editedText,
    temporaryEdits,
    target,
    debugMode,
    signal,
    isOwner,
    isCurrent,
  } = request;
  let candidate: ProgramBundle;
  const rawSources = cloneSources(currentRawSources);
  let memorySources: ProgramSource[];

  if (rawMode) {
    if (!workspace) throw new Error("source workspace is unavailable");
    if (!target?.writable) throw new Error("source target is not writable");
    const targetSource = rawSources[sourceIndex];
    if (!targetSource) throw new Error("source target is unavailable");
    targetSource.text = editedText;
    candidate = workspace.build(rawSources);
    if (debugMode !== undefined) candidate.debugMode = debugMode;
    memorySources = bundleSources(candidate);
    const memoryIdentity = indexSourceIdentities(memorySources);
    applySourceEdits(
      memorySources,
      temporaryEdits,
      rawOnly ? "" : memoryIdentity.identities[memorySourceIndex] ?? "",
      bundleSources(bundle),
    );
  } else {
    candidate = cloneBundle(bundle);
    memorySources = bundleSources(candidate);
    const targetSource = memorySources[sourceIndex];
    if (!targetSource) throw new Error("source target is unavailable");
    targetSource.text = editedText;
  }

  await abortableHostWait(Promise.resolve(target?.validate?.(signal)), signal);
  if (!isOwner() || signal.aborted || !isCurrent()) {
    return { candidate, rawSources, memorySources, diagnostics: [], stale: true, committed: false };
  }
  const pause = pauseRuntimeForSelection(runtime);
  try {
    if (await abortableHostWait(pause.readyOrHost, signal) === "waitingHost") {
      throw new Error("Source reload is unavailable while a host request is pending");
    }
    if (!isOwner() || signal.aborted || !isCurrent()) {
      return { candidate, rawSources, memorySources, diagnostics: [], stale: true, committed: false };
    }

    const transaction = await beginRuntimeReload(runtime);
    let accepted = false;
    let failure: unknown;
    try {
      const diagnostics = await hotReloadRuntime(runtime, candidate);
      if (!isOwner() || signal.aborted || !isCurrent()) {
        return { candidate, rawSources, memorySources, diagnostics, stale: true, committed: false };
      }

      if (target) await target.write(editedText, signal);
      else if (!isOwner() || signal.aborted || !isCurrent()) {
        return { candidate, rawSources, memorySources, diagnostics, stale: true, committed: false };
      }

      accepted = true;
      await finalizeRuntimeReload(transaction);
      return { candidate, rawSources, memorySources, diagnostics, stale: !isOwner(), committed: Boolean(target) };
    } catch (error) {
      failure = error;
      if (accepted && isOwner()) failRuntimeReloadRollback(runtime, error);
      throw error;
    } finally {
      if (!accepted) {
        try {
          await abortRuntimeReload(transaction);
        } catch (error) {
          const rollbackFailure = new AggregateError(
            failure === undefined ? [error] : [failure, error],
            "Source operation rollback failed. Restart the runtime.",
          );
          if (isOwner()) failRuntimeReloadRollback(runtime, rollbackFailure);
          throw rollbackFailure;
        }
      }
    }
  } finally {
    await pause.resume();
  }
}
