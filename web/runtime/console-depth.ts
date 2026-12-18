export function updateConsoleDepths(root: HTMLElement): void {
  const elements = [...root.querySelectorAll<HTMLElement>(".console-division[data-depth], .gfx-depth-plane[data-depth]")];
  const depths = [...new Set([0, ...elements.map((element) => Number(element.dataset.depth))])].sort((a, b) => b - a);
  const zero = depths.indexOf(0);
  const order = new Map(depths.map((depth, index) => [depth, (index - zero) * 4 + (depth === 0 ? 2 : 0)]));
  for (const element of elements) {
    const depth = Number(element.dataset.depth);
    const value = String(order.get(depth));
    if (element.style.zIndex !== value) element.style.zIndex = value;
  }
}
