type NavigationAction = () => boolean;

export class KeyNavigation {
  readonly #document: Document;
  #focusRevision = 0;
  #movingFocus = false;
  #lastFocused: HTMLElement | null = null;

  constructor(document: Document) {
    this.#document = document;
    document.addEventListener("focusin", this.#trackFocus, true);
    document.addEventListener("focusout", this.#trackFocus, true);
    document.defaultView?.addEventListener("blur", this.#trackFocus);
  }

  capture(event: KeyboardEvent): NavigationAction | undefined {
    if (event.ctrlKey || event.altKey || event.metaKey) return undefined;
    const target = event.target;
    if (!(target instanceof HTMLElement) || this.#document.activeElement !== target) return undefined;

    const tab = event.key === "Tab";
    const scroll = !event.shiftKey && target.closest("button.console-choice") &&
      ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "PageDown", "PageUp", "Home", "End"].includes(event.key);
    if (!tab && !scroll) return undefined;

    const revision = this.#focusRevision;
    const key = event.key;
    const shift = event.shiftKey;
    return () => {
      if (revision !== this.#focusRevision || !target.isConnected) return true;
      const current = this.#document.activeElement;
      if (!(current instanceof HTMLElement) || !current.isConnected) return true;
      if (tab) this.#tab(current, shift);
      else if (current.closest("button.console-choice")) this.#scroll(current, key);
      return true;
    };
  }

  readonly #trackFocus = (event: Event): void => {
    if (event.type === "focusout" && event.target instanceof HTMLElement && event.target !== this.#document.body) {
      this.#lastFocused = event.target;
    }
    if (!this.#movingFocus) this.#focusRevision += 1;
  };

  #tab(current: HTMLElement, shift: boolean): void {
    const view = this.#document.defaultView;
    if (!view) return;
    const focusable = Array.from(this.#document.querySelectorAll<HTMLElement>(
      "a[href], area[href], button, input, select, textarea, iframe, summary, [tabindex], [contenteditable]",
    )).filter((element) =>
      element.tabIndex >= 0 &&
      !element.matches(":disabled") &&
      !element.closest("[inert]") &&
      element.getClientRects().length > 0 &&
      view.getComputedStyle(element).visibility === "visible",
    ).sort((left, right) => (left.tabIndex || Infinity) - (right.tabIndex || Infinity));
    const body = current === this.#document.body || current === this.#document.documentElement;
    const anchor = body && this.#lastFocused?.isConnected ? this.#lastFocused : current;
    const index = focusable.indexOf(anchor);
    const next = index >= 0
      ? focusable[index + (shift ? -1 : 1)]
      : body ? focusable[shift ? focusable.length - 1 : 0] : undefined;
    this.#movingFocus = true;
    try {
      if (next) next.focus();
      else current.blur();
    } finally {
      this.#movingFocus = false;
    }
  }

  #scroll(current: HTMLElement, key: string): void {
    const view = this.#document.defaultView;
    if (!view) return;
    const horizontal = key === "ArrowLeft" || key === "ArrowRight";
    const backward = key === "ArrowLeft" || key === "ArrowUp" || key === "PageUp" || key === "Home";
    const root = this.#document.scrollingElement;
    for (let element = current.parentElement; element; element = element.parentElement) {
      const style = view.getComputedStyle(element);
      const overflow = horizontal ? style.overflowX : style.overflowY;
      if (!["auto", "scroll", "overlay"].includes(overflow) && !(element === root && overflow === "visible")) continue;
      const overscroll = horizontal ? style.overscrollBehaviorX : style.overscrollBehaviorY;
      const extent = horizontal ? element.scrollWidth - element.clientWidth : element.scrollHeight - element.clientHeight;
      if (extent <= 0) {
        if (overscroll === "contain" || overscroll === "none") return;
        continue;
      }
      const before = horizontal ? element.scrollLeft : element.scrollTop;
      if (key === "Home" || key === "End") {
        element.scrollTo({ top: backward ? 0 : element.scrollHeight, behavior: "instant" });
      } else {
        const page = key === "PageUp" || key === "PageDown";
        const amount = page ? Math.max(40, element.clientHeight * 0.875) : 40;
        const delta = backward ? -amount : amount;
        element.scrollBy({ left: horizontal ? delta : 0, top: horizontal ? 0 : delta, behavior: "instant" });
      }
      if ((horizontal ? element.scrollLeft : element.scrollTop) !== before) return;
      if (overscroll === "contain" || overscroll === "none") return;
    }
  }
}
