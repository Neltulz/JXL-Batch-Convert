/** Window a variable-height list using measured row heights and a conservative estimate. */
export function virtualOffsets(
  ids: readonly string[],
  heights: ReadonlyMap<string, number>,
  estimate: number,
  gap: number
): number[] {
  const offsets = [0];
  for (const id of ids)
    offsets.push(offsets[offsets.length - 1] + (heights.get(id) ?? estimate) + gap);
  return offsets;
}
function indexAt(offsets: readonly number[], target: number): number {
  let low = 0,
    high = offsets.length - 1;
  while (low < high) {
    const mid = Math.floor((low + high + 1) / 2);
    if (offsets[mid] <= target) low = mid;
    else high = mid - 1;
  }
  return Math.min(low, Math.max(0, offsets.length - 2));
}
export function virtualRange(
  offsets: readonly number[],
  top: number,
  height: number,
  overscan: number
): { start: number; end: number } {
  const count = Math.max(0, offsets.length - 1);
  if (!count) return { start: 0, end: 0 };
  const start = Math.max(0, indexAt(offsets, Math.max(0, top)) - overscan);
  const end = Math.min(
    count,
    indexAt(offsets, Math.max(0, top) + Math.max(0, height)) + 1 + overscan
  );
  return { start, end };
}
