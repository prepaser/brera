import {
  RuntimeSession,
  type RuntimeController,
} from "./controller.js";
import type { CompileDiagnostic, HostRequest, HostResponse, VmEvent } from "./protocol.js";
import type { WorkerCompileProgress } from "./transport.js";
import type { RuntimeHostAdapter } from "./runtime-host-adapter.js";
import type { HostCapabilities, RuntimeLoadReport } from "./runtime-types.js";

export interface LaunchSessionOptions {
  readonly epoch: number;
  readonly isLaunchCurrent: (epoch: number) => boolean;
  readonly isRuntimeCurrent: (runtime: RuntimeController, epoch: number) => boolean;
  readonly isSelectionBlocked: (runtime: RuntimeController) => boolean;
  readonly adapter: RuntimeHostAdapter;
  readonly onEvent: (event: VmEvent, runtime: RuntimeController, epoch: number) => void;
  readonly onDiagnostic: (diagnostic: CompileDiagnostic) => void;
  readonly onCompileProgress: (progress: WorkerCompileProgress) => void;
  readonly onLoadReport?: (report: RuntimeLoadReport) => void;
  readonly beforeExecution?: (lineString: string) => void;
  readonly resolveHost?: (request: HostRequest) => HostResponse | undefined;
  readonly hostExchange?: (request: HostRequest, response: HostResponse) => void | Promise<void>;
  readonly beforeOutput?: (event: Extract<VmEvent, { type: "outputBatch" }>) => void | Promise<void>;
  readonly cacheGraphicsHost?: () => boolean;
}

export interface LaunchSession {
  readonly runtime: RuntimeSession;
  readonly fontsReady: Promise<number>;
  readonly current: () => boolean;
  readonly launchCurrent: () => boolean;
  readonly currentVisible: () => boolean;
  dispose(): Promise<void>;
}

export interface PreparedLaunchRuntimeOptions {
  readonly onCompileProgress?: (progress: WorkerCompileProgress) => void;
  readonly onDiagnostic?: (diagnostic: CompileDiagnostic) => void;
}

export interface PreparedLaunchRuntime {
  readonly runtime: RuntimeSession;
  readonly pendingDiagnostics: readonly CompileDiagnostic[];
  readonly pendingLoadReport: RuntimeLoadReport | null;
  adopt(options: LaunchSessionOptions, active: () => boolean): void;
  publishMetadata(): boolean;
  dispose(): Promise<void>;
}

export function createPreparedLaunchRuntime(
  options: PreparedLaunchRuntimeOptions = {},
): PreparedLaunchRuntime {
  const host: HostCapabilities = {};
  const diagnostics: CompileDiagnostic[] = [];
  let loadReport: RuntimeLoadReport | null = null;
  let attached: {
    readonly options: LaunchSessionOptions;
    readonly active: () => boolean;
  } | null = null;
  let adopted = false;
  let metadataPublished = false;
  let publishedDiagnostics = 0;
  let publishedLoadReport: RuntimeLoadReport | null = null;
  let disposed = false;
  let disposePromise: Promise<void> | null = null;
  let runtime!: RuntimeSession;

  const hooks = {
    beforeExecution: (lineString: string): void => {
      if (attached?.active()) attached.options.beforeExecution?.(lineString);
    },
    resolveHost: (request: HostRequest): HostResponse | undefined =>
      attached?.options.resolveHost?.(request),
    hostExchange: (request: HostRequest, response: HostResponse): void | Promise<void> =>
      attached?.options.hostExchange?.(request, response),
    beforeOutput: (event: Extract<VmEvent, { type: "outputBatch" }>): void | Promise<void> =>
      attached?.active() ? attached.options.beforeOutput?.(event) : undefined,
    cacheGraphicsHost: (): boolean => attached?.active() === true && attached.options.cacheGraphicsHost?.() === true,
  };
  runtime = new RuntimeSession(
    {
      host,
      onEvent: (event) => {
        if (attached?.active()) {
          attached.options.onEvent(event, runtime, attached.options.epoch);
        }
      },
      onDiagnostic: (diagnostic) => {
        diagnostics.push(diagnostic);
        if (!adopted) options.onDiagnostic?.(diagnostic);
        else if (metadataPublished) attached?.options.onDiagnostic(diagnostic);
      },
      onCompileProgress: (progress) => {
        if (!adopted) options.onCompileProgress?.(progress);
        else attached?.options.onCompileProgress(progress);
      },
      onLoadReport: (report) => {
        loadReport = report;
        if (adopted && metadataPublished && attached?.active()) {
          attached.options.onLoadReport?.(report);
        }
      },
    },
    hooks,
  );

  const prepared: PreparedLaunchRuntime = {
    runtime,
    pendingDiagnostics: diagnostics,
    get pendingLoadReport() {
      return loadReport;
    },
    adopt(launchOptions, active) {
      if (adopted || disposed) throw new Error("prepared runtime is no longer available");
      Object.assign(host, launchOptions.adapter.capabilities);
      try {
        launchOptions.adapter.setOwner(runtime);
      } catch (error) {
        for (const key of Object.keys(launchOptions.adapter.capabilities)) {
          delete host[key as keyof HostCapabilities];
        }
        throw error;
      }
      attached = { options: launchOptions, active };
      adopted = true;
    },
    publishMetadata() {
      if (!adopted || metadataPublished || !attached?.active()) return false;
      while (publishedDiagnostics < diagnostics.length) {
        if (!attached?.active()) return false;
        const diagnostic = diagnostics[publishedDiagnostics];
        if (diagnostic) attached.options.onDiagnostic(diagnostic);
        publishedDiagnostics += 1;
        if (!attached?.active()) return false;
      }
      if (loadReport && publishedLoadReport !== loadReport) {
        if (!attached?.active()) return false;
        attached.options.onLoadReport?.(loadReport);
        publishedLoadReport = loadReport;
        if (!attached?.active()) return false;
      }
      metadataPublished = true;
      return true;
    },
    dispose() {
      if (adopted) return Promise.reject(new Error("prepared runtime has been adopted"));
      if (disposed) return Promise.resolve();
      if (disposePromise) return disposePromise;
      const attempt = runtime.dispose().then(() => {
        disposed = true;
      });
      disposePromise = attempt.then(
        () => undefined,
        (error) => {
          disposePromise = null;
          throw error;
        },
      );
      return disposePromise;
    },
  };
  return prepared;
}

export function createLaunchSession(
  options: LaunchSessionOptions,
  prepared?: PreparedLaunchRuntime,
): LaunchSession {
  let disposed = false;
  let disposing = false;
  let disposePromise: Promise<void> | null = null;
  let runtime!: RuntimeSession;
  const active = () =>
    !disposed &&
    !disposing &&
    options.isRuntimeCurrent(runtime, options.epoch);
  const launchCurrent = () => active() && options.isLaunchCurrent(options.epoch);
  const currentVisible = () => active() && !options.isSelectionBlocked(runtime);

  try {
    if (prepared) {
      runtime = prepared.runtime;
      prepared.adopt(options, active);
    } else {
      const hooks: {
        beforeExecution?: (lineString: string) => void;
        resolveHost?: (request: HostRequest) => HostResponse | undefined;
        hostExchange?: (request: HostRequest, response: HostResponse) => void | Promise<void>;
        beforeOutput?: (event: Extract<VmEvent, { type: "outputBatch" }>) => void | Promise<void>;
        cacheGraphicsHost?: () => boolean;
      } = {};
      if (options.resolveHost) hooks.resolveHost = options.resolveHost;
      if (options.hostExchange) hooks.hostExchange = options.hostExchange;
      if (options.beforeOutput) hooks.beforeOutput = (event) => active() ? options.beforeOutput?.(event) : undefined;
      if (options.cacheGraphicsHost) hooks.cacheGraphicsHost = options.cacheGraphicsHost;
      if (options.beforeExecution) hooks.beforeExecution = (lineString) => {
        if (active()) options.beforeExecution?.(lineString);
      };
      runtime = new RuntimeSession(
        {
          onEvent: (event) => {
            if (!active()) return;
            options.onEvent(event, runtime, options.epoch);
          },
          onDiagnostic: options.onDiagnostic,
          onCompileProgress: options.onCompileProgress,
          onLoadReport: (report) => {
            if (active()) options.onLoadReport?.(report);
          },
          host: options.adapter.capabilities,
        },
        hooks,
      );
      options.adapter.setOwner(runtime);
    }
  } catch (error) {
    try {
      options.adapter.dispose();
    } catch (cleanupError) {
      throw new AggregateError(
        [error, cleanupError],
        "runtime session setup and cleanup failed",
      );
    }
    throw error;
  }

  return {
    runtime,
    fontsReady: options.adapter.fontsReady,
    current: active,
    launchCurrent,
    currentVisible,
    dispose() {
      if (disposed) return Promise.resolve();
      if (disposePromise) return disposePromise;
      disposing = true;
      const attempt = (async () => {
        try {
          await runtime.dispose();
          options.adapter.dispose();
          disposed = true;
        } catch (error) {
          throw error;
        } finally {
          disposing = false;
        }
      })();
      const promise = attempt.then(
        () => undefined,
        (error) => {
          disposePromise = null;
          throw error;
        },
      );
      disposePromise = promise;
      return disposePromise;
    },
  };
}
