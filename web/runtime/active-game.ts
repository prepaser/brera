import type { MemoryWriteOverlay } from "./project.js";
import type { FileProvider } from "./provider.js";
import type { ProgramBundle } from "./protocol.js";
import type { QuickStorage } from "./quick-store.js";
import type { RuntimeController } from "./controller.js";
import type { RuntimeHostAdapter } from "./runtime-host-adapter.js";
import type { LaunchSession } from "./launch-session.js";

export interface ActiveGame<TSource, TWatch> {
  readonly runtime: RuntimeController;
  readonly runtimeEpoch: number;
  readonly launchEpoch: number;
  readonly provider: FileProvider;
  readonly adapter: RuntimeHostAdapter;
  readonly session: LaunchSession;
  readonly memoryOverlay: MemoryWriteOverlay;
  readonly projectName: string;
  readonly project: ProgramBundle;
  readonly source: TSource | null;
  readonly watch: TWatch | null;
  readonly quickStore: QuickStorage | null;
  readonly extensionScoped: boolean;
  readonly quickScope: string;
  current(): boolean;
  launchCurrent(): boolean;
  visible(): boolean;
  publish(): void;
  setProject(project: ProgramBundle): void;
  setSource(source: TSource): void;
  setWatch(watch: TWatch): void;
  setQuickScope(scope: string): void;
  setReady(watch: TWatch, quickStore: QuickStorage, extensionScoped: boolean, quickScope: string): void;
  abort(): Promise<void>;
  close(): Promise<boolean>;
}

export interface ActiveGameOptions<TSource, TWatch> {
  readonly runtime: RuntimeController;
  readonly runtimeEpoch: number;
  readonly launchEpoch: number;
  readonly provider: FileProvider;
  readonly adapter: RuntimeHostAdapter;
  readonly session: LaunchSession;
  readonly memoryOverlay: MemoryWriteOverlay;
  readonly projectName: string;
  readonly project: ProgramBundle;
  readonly isLaunchCurrent: (epoch: number) => boolean;
  readonly isRuntimeCurrent: (runtime: RuntimeController, epoch: number) => boolean;
  readonly isSelectionBlocked: (runtime: RuntimeController) => boolean;
  readonly publish: (game: ActiveGame<TSource, TWatch>) => void;
  readonly unpublish: (game: ActiveGame<TSource, TWatch>) => void;
}

export function createActiveGame<TSource, TWatch>(
  options: ActiveGameOptions<TSource, TWatch>,
): ActiveGame<TSource, TWatch> {
  let project = options.project;
  let source: TSource | null = null;
  let watch: TWatch | null = null;
  let quickStore: QuickStorage | null = null;
  let extensionScoped = false;
  let quickScope = "";
  let published = false;
  let disposed = false;
  let disposePromise: Promise<void> | null = null;

  const disposeSession = (): Promise<void> => {
    if (disposePromise) return disposePromise;
    const pending = options.session.dispose().then(
      () => {
        disposed = true;
      },
      (error) => {
        disposePromise = null;
        throw error;
      },
    );
    disposePromise = pending;
    return pending;
  };

  const game: ActiveGame<TSource, TWatch> = {
    runtime: options.runtime,
    runtimeEpoch: options.runtimeEpoch,
    launchEpoch: options.launchEpoch,
    provider: options.provider,
    adapter: options.adapter,
    session: options.session,
    memoryOverlay: options.memoryOverlay,
    projectName: options.projectName,
    get project() { return project; },
    get source() { return source; },
    get watch() { return watch; },
    get quickStore() { return quickStore; },
    get extensionScoped() { return extensionScoped; },
    get quickScope() { return quickScope; },
    current: () => !disposed && options.isRuntimeCurrent(options.runtime, options.runtimeEpoch),
    launchCurrent: () => !disposed &&
      options.isRuntimeCurrent(options.runtime, options.runtimeEpoch) &&
      options.isLaunchCurrent(options.launchEpoch),
    visible: () => !disposed &&
      options.isRuntimeCurrent(options.runtime, options.runtimeEpoch) &&
      !options.isSelectionBlocked(options.runtime),
    publish() {
      if (disposed) throw new Error("cannot publish a disposed game");
      options.publish(game);
      published = true;
    },
    setProject(next) {
      if (disposed) return;
      project = next;
    },
    setSource(next) {
      if (disposed) return;
      source = next;
    },
    setWatch(nextWatch) {
      if (disposed) return;
      watch = nextWatch;
    },
    setQuickScope(nextQuickScope) {
      if (disposed) return;
      quickScope = nextQuickScope;
    },
    setReady(nextWatch, nextQuickStore, nextExtensionScoped, nextQuickScope) {
      if (disposed) return;
      watch = nextWatch;
      quickStore = nextQuickStore;
      extensionScoped = nextExtensionScoped;
      quickScope = nextQuickScope;
    },
    abort() {
      if (disposePromise) return disposePromise;
      if (disposed) return Promise.resolve();
      return disposeSession().then(() => {
        if (published) options.unpublish(game);
        published = false;
      });
    },
    async close() {
      if (disposed) return false;
      if (!game.current()) return false;
      await disposeSession();
      if (!options.isRuntimeCurrent(options.runtime, options.runtimeEpoch)) return false;
      if (published) options.unpublish(game);
      published = false;
      return true;
    },
  };
  return game;
}
