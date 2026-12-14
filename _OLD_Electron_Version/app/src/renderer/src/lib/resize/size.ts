export interface SizeBounds {
  min: number;
  max: number;
}
export function clampSize(value: number, bounds: SizeBounds): number {
  return Math.round(Math.min(Math.max(bounds.max, bounds.min), Math.max(bounds.min, value)));
}
export function draggedSize(
  startSize: number,
  delta: number,
  direction: 1 | -1,
  bounds: SizeBounds
): number {
  return clampSize(startSize + delta * direction, bounds);
}
export function keyboardSize(
  value: number,
  key: string,
  axis: 'x' | 'y',
  direction: 1 | -1,
  bounds: SizeBounds,
  shift = false
): number | null {
  if (key === 'Home') return bounds.min;
  if (key === 'End') return bounds.max;
  const decrease = axis === 'x' ? 'ArrowLeft' : 'ArrowUp';
  const increase = axis === 'x' ? 'ArrowRight' : 'ArrowDown';
  if (key !== decrease && key !== increase) return null;
  return draggedSize(value, (key === increase ? 1 : -1) * (shift ? 32 : 8), direction, bounds);
}
