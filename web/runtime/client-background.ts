import { ClientBackgroundPlaneBudgetError, type ProjectHost } from "./project.js";
import { updateConsoleDepths } from "./console-depth.js";

export class ClientBackgroundRenderer {
  readonly #back: HTMLCanvasElement;
  readonly #front: HTMLCanvasElement;
  readonly #console: HTMLElement;
  readonly #host: ProjectHost;
  readonly #observer: ResizeObserver;
  readonly #displayObserver: MutationObserver | null;
  readonly #depthObserver: MutationObserver | null;
  readonly #island: HTMLElement | null;
  #planeRoot: HTMLElement | null = null;
  #depths: number[] = [];
  #depthKey = "";
  #selected = -1;
  #frame = 0;
  #animationTimer = 0;
  #disposed = false;
  #epoch = 0;
  #revision = 0;
  #renderController: AbortController | null = null;
  #layoutKey: string | null = null;
  #planeScaleLimit = Infinity;
  #redraw = true;
  #presented = false;
  #presentationFailed = false;
  #checkpoint: Promise<void> | null = null;
  #deferredInvalidation = false;
  #deferredForce = false;
  #checkpointGeneration = 0;
  #inputWaiting = false;
  #inputAnimationInterval: number | null = null;

  constructor(
    back: HTMLCanvasElement,
    front: HTMLCanvasElement,
    consoleElement: HTMLElement,
    host: ProjectHost,
    readonly onError?: (error: unknown) => void,
    readonly onRecovered?: () => void,
  ) {
    this.#back = back;
    this.#front = front;
    this.#console = consoleElement;
    this.#host = host;
    this.#island = consoleElement.parentElement?.querySelector<HTMLElement>(
      ".console-island",
    ) ?? null;
    this.#observer = new ResizeObserver(this.syncLayout);
    this.#observer.observe(consoleElement);
    for (const parent of new Set([back.parentElement, consoleElement.parentElement])) {
      if (parent) this.#observer.observe(parent);
    }
    globalThis.addEventListener("resize", this.syncLayout);
    globalThis.visualViewport?.addEventListener("resize", this.syncLayout);
    this.#displayObserver = typeof MutationObserver === "undefined"
      ? null
      : new MutationObserver(this.syncLayout);
    this.#displayObserver?.observe(consoleElement, {
      attributes: true,
      attributeFilter: ["class", "style"],
    });
    this.#displayObserver?.observe(consoleElement.ownerDocument.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style"],
    });
    this.#depthObserver = typeof MutationObserver === "undefined"
      ? null
      : new MutationObserver(this.syncDepths);
    this.#depthObserver?.observe(consoleElement, { childList: true, subtree: true });
    consoleElement.ownerDocument?.fonts?.addEventListener("loadingdone", this.syncLayout);
    host.setClientBackgroundInvalidator((resetSelection) => {
      if (resetSelection && this.#selected !== -1) this.select(-1);
      else {
        this.refreshTooltip();
        this.invalidate();
      }
    });
    this.syncLayout();
    this.syncDepths();
  }

  select(button: number): void {
    if (button === this.#selected) {
      this.refreshTooltip();
      return;
    }
    this.#selected = button;
    this.refreshTooltip();
    this.invalidateForInput();
  }

  setInputWait(waiting: boolean, animationInterval: number | null = null): void {
    this.#inputWaiting = waiting;
    this.#inputAnimationInterval = waiting && animationInterval !== null && animationInterval > 0 ? animationInterval : null;
    globalThis.clearTimeout(this.#animationTimer);
    this.#animationTimer = 0;
    if (waiting) return;
    this.#deferredForce = false;
    if (this.#redraw) this.invalidate();
    else {
      cancelAnimationFrame(this.#frame);
      this.#frame = 0;
      if (!this.#checkpoint) {
        this.#revision += 1;
        this.#renderController?.abort();
      }
    }
  }

  private refreshTooltip(): void {
    this.#console.title = this.#host.clientBackgroundTooltip(this.#selected).replaceAll("<br>", "\n");
  }

  buttonAt(x: number, y: number): number {
    if (x < 0 || y < 0 || x >= this.#console.clientWidth || y >= this.#console.clientHeight) return -1;
    return this.#host.clientBackgroundButtonAt(x, y, this.#console.clientHeight);
  }

  beginReplay(): { rollback(): void; commit(): void } {
    const selected = this.#selected;
    const epoch = this.#epoch;
    let active = true;
    return {
      commit: () => { active = false; },
      rollback: () => {
        if (!active) return;
        active = false;
        if (!this.#disposed && epoch === this.#epoch) this.select(selected);
      },
    };
  }

  dispose(): void {
    this.#disposed = true;
    this.#epoch += 1;
    this.#observer.disconnect();
    this.#displayObserver?.disconnect();
    this.#depthObserver?.disconnect();
    this.#console.ownerDocument?.fonts?.removeEventListener("loadingdone", this.syncLayout);
    globalThis.removeEventListener("resize", this.syncLayout);
    globalThis.visualViewport?.removeEventListener("resize", this.syncLayout);
    this.#host.setClientBackgroundInvalidator(null);
    this.#renderController?.abort();
    this.#renderController = null;
    cancelAnimationFrame(this.#frame);
    this.#frame = 0;
    globalThis.clearTimeout(this.#animationTimer);
    this.#animationTimer = 0;
    this.clear();
  }

  readonly invalidate = (): void => this.invalidateScene(false);

  private invalidateForInput(): void {
    this.invalidateScene(this.#inputWaiting);
  }

  private invalidateScene(force: boolean): void {
    if (this.#disposed) return;
    if (this.#checkpoint) {
      this.#deferredInvalidation = true;
      this.#deferredForce ||= force;
      return;
    }
    if (!this.#redraw && !force) return;
    this.#revision += 1;
    this.#renderController?.abort();
    if (this.#animationTimer) {
      globalThis.clearTimeout(this.#animationTimer);
      this.#animationTimer = 0;
    }
    if ((this.#redraw || force) && !this.#frame) {
      this.#frame = requestAnimationFrame(() => void this.render().catch(() => undefined));
    }
  }

  setRedraw(enabled: boolean, checkpoint = false): void {
    if (this.#redraw === enabled) return;
    this.#redraw = enabled;
    if (!enabled) {
      if (this.#checkpoint) this.#deferredInvalidation = true;
      else {
        this.#revision += 1;
        this.#renderController?.abort();
      }
      cancelAnimationFrame(this.#frame);
      this.#frame = 0;
      globalThis.clearTimeout(this.#animationTimer);
      this.#animationTimer = 0;
    } else if (!checkpoint) this.invalidate();
  }

  present(): Promise<void> {
    if (this.#disposed) return Promise.resolve();
    if (this.#checkpoint) {
      const generation = this.#checkpointGeneration;
      return this.#checkpoint.then(() => generation === this.#checkpointGeneration ? this.present() : undefined);
    }
    if (!this.#presented && !this.#host.hasClientBackground()) return Promise.resolve();
    this.#revision += 1;
    this.#renderController?.abort();
    cancelAnimationFrame(this.#frame);
    this.#frame = 0;
    globalThis.clearTimeout(this.#animationTimer);
    this.#animationTimer = 0;
    const pending = this.render();
    this.#checkpoint = pending;
    return pending.finally(() => {
      if (this.#checkpoint !== pending) return;
      this.#checkpoint = null;
      const deferred = this.#deferredInvalidation;
      const force = this.#deferredForce;
      this.#deferredInvalidation = false;
      this.#deferredForce = false;
      if (deferred && (this.#redraw || force)) this.invalidateScene(force);
    });
  }

  resetRedraw(enabled: boolean): void {
    this.#checkpointGeneration += 1;
    this.#checkpoint = null;
    this.#deferredInvalidation = false;
    this.#deferredForce = false;
    this.#redraw = enabled;
    this.#revision += 1;
    this.#renderController?.abort();
    cancelAnimationFrame(this.#frame);
    this.#frame = 0;
    globalThis.clearTimeout(this.#animationTimer);
    this.#animationTimer = 0;
    if (enabled) this.invalidate();
  }

  private async render(): Promise<void> {
    if (this.#disposed) return;
    const epoch = this.#epoch;
    const revision = this.#revision;
    this.#frame = 0;
    const width = this.#console.clientWidth;
    const height = this.#console.clientHeight;
    const scale = globalThis.devicePixelRatio || 1;
    const controller = new AbortController();
    this.#renderController = controller;
    let nextFrame: number | null = null;
    try {
      const current = () =>
        !this.#disposed &&
        epoch === this.#epoch &&
        revision === this.#revision;
      let frame = { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)), scale };
      if (this.#depths.length) {
        const retainedPixels = [...this.#planeRoot?.querySelectorAll<HTMLCanvasElement>("canvas") ?? []]
          .reduce((sum, canvas) => sum + canvas.width * canvas.height, 0);
        let planeScale = Math.min(scale, this.#planeScaleLimit);
        for (;;) {
          frame = { width: Math.max(1, Math.round(width * planeScale)), height: Math.max(1, Math.round(height * planeScale)), scale: planeScale };
          try {
            nextFrame = await this.#host.renderClientBackgroundPlanes(
              this.#depths, height, this.#selected, current, controller.signal, frame, retainedPixels,
              (planes) => this.publishPlanes(planes, frame),
            );
            break;
          } catch (error) {
            if (!(error instanceof ClientBackgroundPlaneBudgetError) || planeScale <= 0.125 || !current()) throw error;
            planeScale = Math.max(0.125, planeScale * 0.8);
            this.#planeScaleLimit = planeScale;
          }
        }
      } else {
        const back = this.#back.getContext("2d");
        const front = this.#front.getContext("2d");
        if (!back || !front) throw new Error("client background canvas context is unavailable");
        nextFrame = await this.#host.renderClientBackground(
          back,
          front,
          width,
          height,
          this.#selected,
          current,
          controller.signal,
          frame,
          () => {
            this.#planeRoot?.remove();
            this.#planeRoot = null;
            this.#back.style.visibility = "";
            this.#front.style.visibility = "";
          },
        );
      }
    } catch (error) {
      if (controller.signal.aborted || this.#disposed || epoch !== this.#epoch || revision !== this.#revision) return;
      this.#presentationFailed = true;
      this.onError?.(error);
      throw error;
    } finally {
      if (this.#renderController === controller) this.#renderController = null;
    }
    if (this.#disposed || epoch !== this.#epoch) return;
    if (revision !== this.#revision) return;
    if (nextFrame === -1) {
      this.scheduleAnimation(1);
      return;
    }
    this.#console.classList.toggle(
      "has-client-background",
      this.#host.hasClientBackgroundBehind(),
    );
    if (this.#host.hasClientBackground()) {
      this.#console.dataset.clientBackgroundActive = "true";
      this.#presented = true;
    } else {
      delete this.#console.dataset.clientBackgroundActive;
      this.#presented = false;
    }
    if (this.#presentationFailed) {
      this.#presentationFailed = false;
      this.onRecovered?.();
    }
    if (nextFrame !== null) {
      this.scheduleAnimation(nextFrame);
    }
  }

  readonly syncDepths = (): void => {
    if (this.#disposed || typeof this.#console.querySelectorAll !== "function") return;
    const divisions = [...this.#console.querySelectorAll<HTMLElement>(".console-division[data-depth]")];
    const depths = divisions.length
      ? [...new Set([0, ...divisions.map((element) => Number(element.dataset.depth))])].sort((a, b) => b - a)
      : [];
    const key = depths.join(",");
    if (key !== this.#depthKey) {
      this.#depthKey = key;
      this.#depths = depths;
      this.#planeScaleLimit = Infinity;
      this.invalidate();
    }
    if (depths.length && this.#planeRoot && !this.#planeRoot.isConnected) {
      this.#console.querySelector(".console-line")?.prepend(this.#planeRoot);
    }
    updateConsoleDepths(this.#console);
  };

  private publishPlanes(
    planes: readonly { depth: number; canvas: OffscreenCanvas; x: number; y: number }[],
    frame: { readonly width: number; readonly height: number; readonly scale: number },
  ): void {
    const row = this.#console.querySelector<HTMLElement>(".console-line");
    if (!row) return;
    const root = this.#planeRoot ?? this.#console.ownerDocument.createElement("span");
    root.className = "gfx-depth-planes";
    root.setAttribute("aria-hidden", "true");
    const fragment = this.#console.ownerDocument.createDocumentFragment();
    const bounds = this.#console.getBoundingClientRect();
    for (const plane of planes) {
      const canvas = this.#console.ownerDocument.createElement("canvas");
      canvas.className = "gfx-depth-plane";
      canvas.dataset.depth = String(plane.depth);
      canvas.dataset.x = String(plane.x);
      canvas.dataset.y = String(plane.y);
      canvas.width = plane.canvas.width;
      canvas.height = plane.canvas.height;
      canvas.style.left = `${bounds.left + this.#console.clientLeft + plane.x}px`;
      canvas.style.top = `${bounds.top + this.#console.clientTop + plane.y}px`;
      canvas.style.width = `${canvas.width / frame.scale}px`;
      canvas.style.height = `${canvas.height / frame.scale}px`;
      const context = canvas.getContext("2d");
      if (!context) throw new Error("client background canvas context is unavailable");
      context.drawImage(plane.canvas, 0, 0);
      fragment.append(canvas);
    }
    root.replaceChildren(fragment);
    if (!root.isConnected) row.prepend(root);
    this.#planeRoot = root;
    this.#back.style.visibility = "hidden";
    this.#front.style.visibility = "hidden";
    updateConsoleDepths(this.#console);
  }

  readonly syncLayout = (): void => {
    if (this.#disposed) return;
    const consoleRect = this.#console.getBoundingClientRect();
    const parent = this.#back.parentElement;
    const parentRect = parent?.getBoundingClientRect() ?? {
      left: 0,
      top: 0,
    };
    const left =
      consoleRect.left -
      parentRect.left -
      (parent?.clientLeft ?? 0) +
      this.#console.clientLeft;
    const top =
      consoleRect.top -
      parentRect.top -
      (parent?.clientTop ?? 0) +
      this.#console.clientTop;
    const width = this.#console.clientWidth;
    const height = this.#console.clientHeight;
    const source = this.#island ? getComputedStyle(this.#console) : null;
    const layoutKey = JSON.stringify([
      left,
      top,
      width,
      height,
      globalThis.devicePixelRatio || 1,
      source?.padding,
      source?.fontFamily,
      source?.fontSize,
      source?.fontStyle,
      source?.fontWeight,
      source?.lineHeight,
      source?.letterSpacing,
      source?.color,
    ]);
    if (layoutKey === this.#layoutKey) return;
    this.#layoutKey = layoutKey;
    this.#planeScaleLimit = Infinity;
    for (const canvas of [this.#back, this.#front]) {
      canvas.style.left = `${left}px`;
      canvas.style.top = `${top}px`;
      canvas.style.right = "auto";
      canvas.style.bottom = "auto";
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
    }
    for (const canvas of this.#planeRoot?.querySelectorAll<HTMLCanvasElement>("canvas") ?? []) {
      canvas.style.left = `${consoleRect.left + this.#console.clientLeft + Number(canvas.dataset.x)}px`;
      canvas.style.top = `${consoleRect.top + this.#console.clientTop + Number(canvas.dataset.y)}px`;
    }
    if (this.#island && source) {
      const style = this.#island.style;
      style.left = `${left}px`;
      style.top = `${top}px`;
      style.right = "auto";
      style.bottom = "auto";
      style.width = `${width}px`;
      style.height = `${height}px`;
      style.boxSizing = "border-box";
      style.padding = source.padding;
      style.fontFamily = source.fontFamily;
      style.fontSize = source.fontSize;
      style.fontStyle = source.fontStyle;
      style.fontWeight = source.fontWeight;
      style.lineHeight = source.lineHeight;
      style.letterSpacing = source.letterSpacing;
      style.color = source.color;
    }
    this.invalidate();
  };

  private scheduleAnimation(delay: number): void {
    if (this.#animationTimer || this.#disposed) return;
    if (this.#inputWaiting ? this.#inputAnimationInterval === null : !this.#redraw) return;
    if (this.#inputWaiting) delay = this.#inputAnimationInterval!;
    this.#animationTimer = globalThis.setTimeout(() => {
      this.#animationTimer = 0;
      this.invalidateForInput();
    }, Math.max(1, Math.min(delay, 0x7fff_ffff)));
  }

  private clear(): void {
    this.#presented = false;
    this.#planeRoot?.remove();
    this.#planeRoot = null;
    for (const canvas of [this.#back, this.#front]) {
      canvas.getContext("2d")?.clearRect(0, 0, canvas.width, canvas.height);
      canvas.style.visibility = "";
    }
    this.#console.removeAttribute("title");
    this.#console.classList.remove("has-client-background");
    delete this.#console.dataset.clientBackgroundActive;
  }
}
