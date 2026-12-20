declare global {
  type BreraRestartSource = Exclude<import("./recent-selection-store.js").LaunchSource, { kind: "local" }>;
  interface BreraRestartContext {
    project: BreraRestartSource | { kind: "player" };
    extension: BreraRestartSource | null;
    extensions?: BreraRestartSource[];
    automaticPackages?: BreraRestartSource["packages"];
    restarted: true;
  }
  var __BRERA_RESTART_CONTEXT__: unknown;
  const __BRERA_CORE_HASH__: string;
  var __BRERA_WORKER_SOURCE__: string | undefined;
  var __BRERA_LAUNCHER__: boolean | undefined;
  var __BRERA_DESKTOP__: boolean | undefined;
  var __BRERA_DESKTOP_NONCE__: string | undefined;
  var __BRERA_DESKTOP_PAGE_ID__: string | undefined;
  var breraDesktopGetMemoryUsage:
    | ((nonce: string, pageId: string) => Promise<string>)
    | undefined;
  var __BRERA_NATIVE_ROOT_ID__: string | undefined;
  var __BRERA_NATIVE_ROOT_CANONICAL__: string | undefined;
  var __BRERA_NATIVE_ROOT_ALIASES__: readonly string[] | undefined;
  var __BRERA_NATIVE_ROOT_AMBIGUOUS_ALIASES__: readonly string[] | undefined;
  var __BRERA_NATIVE_ROOT_WARNING__: string | undefined;
  var breraDesktopListExtensions: ((nonce: string) => Promise<string[]>) | undefined;
  var breraDesktopReadExtension: ((id: string, nonce: string) => Promise<string>) | undefined;
  var breraDesktopInstallExtension: ((id: string, archive: string, nonce: string) => Promise<void>) | undefined;
  var breraDesktopRemoveExtension: ((id: string, nonce: string) => Promise<void>) | undefined;
  var breraDesktopReadSettings:
    | ((key: string, nonce: string) => Promise<string>)
    | undefined;
  var breraDesktopBeginSettingsWriter:
    | ((nonce: string) => Promise<number>)
    | undefined;
  var breraDesktopWriteSettings:
    | ((key: string, value: string, epoch: number, sequence: number, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopCompareSettings:
    | ((key: string, expected: string, value: string, epoch: number, sequence: number, nonce: string) => Promise<boolean>)
    | undefined;
  var breraDesktopTryLockQuickSave:
    | ((key: string, pageId: string, nonce: string) => Promise<string>)
    | undefined;
  var breraDesktopUnlockQuickSave:
    | ((token: string, pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopCheckQuickSaveLock:
    | ((key: string, token: string, pageId: string, nonce: string) => Promise<boolean>)
    | undefined;
  var breraDesktopReadQuickSave:
    | ((key: string, nonce: string) => Promise<string>)
    | undefined;
  var breraDesktopWriteQuickSave:
    | ((key: string, value: string, authoritative: boolean, token: string, pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopQuickSaveAuthoritative:
    | ((key: string, nonce: string) => Promise<boolean>)
    | undefined;
  var breraDesktopClearQuickSaveAuthority:
    | ((key: string, token: string, pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopFinalizeQuickSave:
    | ((key: string, expected: string, token: string, pageId: string, nonce: string) => Promise<boolean>)
    | undefined;
  var breraDesktopDiscardQuickSaveJournal:
    | ((key: string, expected: string, token: string, pageId: string, nonce: string) => Promise<boolean>)
    | undefined;
  var breraDesktopReadQuickSaveJournal:
    | ((key: string, nonce: string) => Promise<string>)
    | undefined;
  var breraDesktopWriteQuickSaveJournal:
    | ((key: string, value: string, token: string, pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopQuit:
    | ((nonce: string, pageId: string) => Promise<void>)
    | undefined;
  var breraDesktopRestart:
    | ((context: string, nonce: string, pageId: string) => Promise<void>)
    | undefined;
  var breraDesktopPickDirectory:
    | ((
        kind: "project" | "extension",
        nonce: string,
        pageId: string,
      ) => Promise<BreraDesktopDirectory | null>)
    | undefined;
  var breraDesktopOpenGame:
    | ((nonce: string, pageId: string, parentMountId: string, relativePath: string) => Promise<BreraDesktopDirectory>)
    | undefined;
  var breraDesktopBeginPage:
    | ((pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopReopenDirectory:
    | ((kind: "project" | "extension", nonce: string, pageId: string, identity: string) => Promise<BreraDesktopDirectory>)
    | undefined;
  var breraDesktopEndPage:
    | ((pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopHeartbeat:
    | ((pageId: string, nonce: string) => Promise<void>)
    | undefined;
  var breraDesktopReleaseMount:
    | ((mountId: string, nonce: string) => Promise<void>)
    | undefined;
  var Brera: import("./public.js").BreraApi | undefined;

  interface BreraDesktopDirectory {
    readonly mountId: string;
    readonly url: string;
    readonly name: string;
    readonly identity?: string;
    readonly aliases?: readonly string[];
    readonly ambiguousAliases?: readonly string[];
    readonly canonicalIdentity?: string;
    readonly warning?: string;
  }
}

export {};
