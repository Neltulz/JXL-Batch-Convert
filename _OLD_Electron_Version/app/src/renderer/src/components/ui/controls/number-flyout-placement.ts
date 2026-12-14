export type NumberFlyoutSide = 'right' | 'left' | 'top' | 'bottom';
export type NumberFlyoutPlacement = 'auto' | NumberFlyoutSide;

interface Rect {
  left: number;
  right: number;
  top: number;
  bottom: number;
  width: number;
  height: number;
}

const priorities: Record<NumberFlyoutPlacement, NumberFlyoutSide[]> = {
  auto: ['right', 'left', 'bottom', 'top'],
  right: ['right', 'left', 'bottom', 'top'],
  left: ['left', 'right', 'bottom', 'top'],
  top: ['top', 'bottom', 'right', 'left'],
  bottom: ['bottom', 'top', 'right', 'left']
};

/** Choose a side without depending on DOM measurement or popover lifecycle. */
export function placeNumberFlyout(
  anchor: Rect,
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  placement: NumberFlyoutPlacement = 'auto'
) {
  const edge = 8;
  const gap = 6;
  const { width, height } = size;
  const clamp = (value: number, extent: number, limit: number): number =>
    Math.max(edge, Math.min(value, limit - extent - edge));
  const candidates = priorities[placement].map((side) => {
    const horizontal = side === 'left' || side === 'right';
    const left = horizontal
      ? side === 'right'
        ? anchor.right + gap
        : anchor.left - gap - width
      : clamp(anchor.left + (anchor.width - width) / 2, width, viewport.width);
    const top = horizontal
      ? clamp(anchor.top + (anchor.height - height) / 2, height, viewport.height)
      : side === 'bottom'
        ? anchor.bottom + gap
        : anchor.top - gap - height;
    const visibleWidth = Math.max(
      0,
      Math.min(left + width, viewport.width - edge) - Math.max(edge, left)
    );
    const visibleHeight = Math.max(
      0,
      Math.min(top + height, viewport.height - edge) - Math.max(edge, top)
    );
    return { side, left, top, visibleArea: visibleWidth * visibleHeight };
  });
  // Prefer a full fit, keeping the requested side first. If none fits, use the
  // side with the most visible space and constrain the result to the viewport.
  const best =
    candidates.find((candidate) => candidate.visibleArea >= width * height) ??
    candidates.reduce((best, candidate) =>
      candidate.visibleArea > best.visibleArea ? candidate : best
    );
  const left = clamp(best.left, width, viewport.width);
  const top = clamp(best.top, height, viewport.height);
  const arrow = (center: number, extent: number): number =>
    Math.max(Math.min(10, extent / 2), Math.min(extent - 10, center));
  return {
    side: best.side,
    left,
    top,
    arrowX: arrow(anchor.left + anchor.width / 2 - left, width),
    arrowY: arrow(anchor.top + anchor.height / 2 - top, height)
  };
}
