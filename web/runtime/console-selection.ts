interface SelectionPaint {
  invalidate(root: HTMLElement): void;
}

const painters = new WeakMap<Document, SelectionPaint>();

export function updateConsoleSelection(root: HTMLElement): void {
  const document = root.ownerDocument;
  let painter = painters.get(document);
  if (!painter) {
    painter = createSelectionPaint(document);
    painters.set(document, painter);
  }
  if (!root.classList.contains("console-selection-managed")) root.classList.add("console-selection-managed");
  painter.invalidate(root);
}

function createSelectionPaint(document: Document): SelectionPaint {
  const view = document.defaultView;
  const painted = new Set<HTMLElement>();
  const observed = new Set<HTMLElement>();
  const divisions = new WeakMap<HTMLElement, HTMLElement[]>();
  let previousRanges: { start: Node; startOffset: number; end: Node; endOffset: number }[] = [];
  let pending = false;
  const divisionRows = (root: HTMLElement): HTMLElement[] => {
    const cached = divisions.get(root);
    if (cached) return cached;
    const rows = new Set<HTMLElement>();
    for (const division of root.querySelectorAll<HTMLElement>(".console-division-segment")) {
      let row: HTMLElement | null = division;
      while (row?.parentElement && row.parentElement !== root) row = row.parentElement;
      if (row?.parentElement === root && row.classList.contains("console-line")) rows.add(row);
    }
    const result = [...rows];
    divisions.set(root, result);
    return result;
  };
  const visibleRows = (root: HTMLElement, viewport: DOMRect): Set<HTMLElement> => {
    const rows = new Set<HTMLElement>(divisionRows(root));
    const children = root.children;
    let low = 0;
    let high = children.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if (children[middle]!.getBoundingClientRect().bottom <= viewport.top) low = middle + 1;
      else high = middle;
    }
    const first = low;
    high = children.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if (children[middle]!.getBoundingClientRect().top < viewport.bottom) low = middle + 1;
      else high = middle;
    }
    for (let index = first; index < low; index += 1) {
      const child = children[index];
      if (child instanceof HTMLElement && child.classList.contains("console-line")) rows.add(child);
    }
    for (const row of [...rows]) {
      for (const nested of row.querySelectorAll<HTMLElement>(".console-line")) rows.add(nested);
    }
    return rows;
  };
  const selectionChanged = (): boolean => {
    const selection = document.getSelection();
    if (!selection || selection.isCollapsed) return previousRanges.length !== 0;
    if (selection.rangeCount !== previousRanges.length) return true;
    return previousRanges.some((previous, index) => {
      const range = selection.getRangeAt(index);
      return range.startContainer !== previous.start || range.startOffset !== previous.startOffset ||
        range.endContainer !== previous.end || range.endOffset !== previous.endOffset;
    });
  };
  const schedule = (): void => {
    if (!view || pending || (!painted.size && !observed.size && document.getSelection()?.isCollapsed !== false)) return;
    pending = true;
    view.requestAnimationFrame(() => {
      pending = false;
      for (const row of painted) {
        row.classList.remove("console-selection-row");
        row.style.removeProperty("--console-selection-images");
        row.style.removeProperty("--console-selection-positions");
        row.style.removeProperty("--console-selection-sizes");
      }
      painted.clear();
      const selection = document.getSelection();
      if (!selection || selection.isCollapsed) {
        previousRanges = [];
        resize?.disconnect();
        observed.clear();
        return;
      }
      const visited = new Set<HTMLElement>();
      const selectedRoots = new Set<HTMLElement>();
      const ranges = Array.from({ length: selection.rangeCount }, (_, index) => selection.getRangeAt(index));
      previousRanges = ranges.map(range => ({
        start: range.startContainer,
        startOffset: range.startOffset,
        end: range.endContainer,
        endOffset: range.endOffset,
      }));
      const paints: { row: HTMLElement; positions: string[]; sizes: string[] }[] = [];
      for (const root of document.querySelectorAll<HTMLElement>(".console-selection-managed")) {
        if (!ranges.some(range => range.intersectsNode(root))) continue;
        selectedRoots.add(root);
        const viewport = root.getBoundingClientRect();
        for (const row of visibleRows(root, viewport)) {
          if (visited.has(row)) continue;
          visited.add(row);
          if (!ranges.some(range => range.intersectsNode(row))) continue;
          const box = row.getBoundingClientRect();
          const fixed = row.closest(".console-division--absolute") !== null;
          const top = fixed ? 0 : viewport.top;
          const bottom = fixed ? (view?.innerHeight ?? 0) : viewport.bottom;
          if (!box.width || !box.height || box.bottom <= top || box.top >= bottom) continue;
          const style = view.getComputedStyle(row);
          const pitch = Number.parseFloat(style.lineHeight);
          if (!Number.isFinite(pitch) || pitch <= 0) continue;
          const width = Number.parseFloat(style.width) || box.width;
          const height = Number.parseFloat(style.height) || box.height;
          const scaleX = width / box.width;
          const scaleY = height / box.height;
          const bands = new Map<number, [number, number][]>();
          for (const selected of ranges) {
            if (!selected.intersectsNode(row)) continue;
            const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
            for (let node = walker.nextNode(); node; node = walker.nextNode()) {
              if (node.parentElement?.closest(".console-line") !== row || !selected.intersectsNode(node)) continue;
              const range = document.createRange();
              range.selectNodeContents(node);
              if (selected.startContainer === node) range.setStart(node, selected.startOffset);
              if (selected.endContainer === node) range.setEnd(node, selected.endOffset);
              if (range.collapsed) continue;
              for (const rect of range.getClientRects()) {
                const left = Math.max(0, (rect.left - box.left) * scaleX);
                const right = Math.min(width, (rect.right - box.left) * scaleX);
                if (right <= left) continue;
                const band = Math.max(0, Math.min(
                  Math.ceil(height / pitch) - 1,
                  Math.floor(((rect.top + rect.bottom) / 2 - box.top) * scaleY / pitch),
                ));
                const intervals = bands.get(band) ?? [];
                intervals.push([left, right]);
                bands.set(band, intervals);
              }
            }
          }
          const positions: string[] = [];
          const sizes: string[] = [];
          for (const [band, intervals] of bands) {
            intervals.sort((a, b) => a[0] - b[0]);
            const merged: [number, number][] = [];
            for (const interval of intervals) {
              const last = merged.at(-1);
              if (last && interval[0] <= last[1]) last[1] = Math.max(last[1], interval[1]);
              else merged.push([...interval]);
            }
            const top = band * pitch;
            const bandHeight = Math.min(pitch, height - top);
            for (const [left, right] of merged) {
              positions.push(`${left}px ${top}px`);
              sizes.push(`${right - left}px ${bandHeight}px`);
            }
          }
          if (!positions.length) continue;
          paints.push({ row, positions, sizes });
        }
      }
      for (const { row, positions, sizes } of paints) {
        row.style.setProperty("--console-selection-images", positions.map(() => "linear-gradient(var(--console-selection),var(--console-selection))").join(","));
        row.style.setProperty("--console-selection-positions", positions.join(","));
        row.style.setProperty("--console-selection-sizes", sizes.join(","));
        row.classList.add("console-selection-row");
        painted.add(row);
      }
      for (const root of observed) {
        if (selectedRoots.has(root)) continue;
        resize?.unobserve(root);
        observed.delete(root);
      }
      for (const root of selectedRoots) {
        if (observed.has(root)) continue;
        resize?.observe(root);
        observed.add(root);
      }
    });
  };
  const resize = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(schedule);
  document.addEventListener("selectionchange", schedule);
  document.addEventListener("scroll", schedule, true);
  document.addEventListener("pointermove", () => {
    if (selectionChanged()) schedule();
  }, { passive: true });
  document.addEventListener("load", schedule, true);
  document.fonts?.addEventListener("loadingdone", schedule);
  view?.addEventListener("resize", schedule);
  return {
    invalidate(root) {
      divisions.delete(root);
      schedule();
    },
  };
}
