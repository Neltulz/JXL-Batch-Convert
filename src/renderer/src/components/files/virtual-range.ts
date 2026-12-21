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

/** Incremental variable-height index: row measurements update in logarithmic time. */
export class VirtualHeightIndex {
  private readonly tree: Float64Array;
  private readonly values: Float64Array;
  readonly count: number;

  constructor(ids: readonly string[], heights: ReadonlyMap<string, number>, estimate: number, private readonly gap: number) {
    this.count = ids.length;
    this.values = new Float64Array(this.count);
    this.tree = new Float64Array(this.count + 1);
    for (let i = 0; i < this.count; i++) {
      const value = (heights.get(ids[i]) ?? estimate) + gap;
      this.values[i] = value;
      this.tree[i + 1] += value;
      const parent = (i + 1) + ((i + 1) & -(i + 1));
      if (parent <= this.count) this.tree[parent] += this.tree[i + 1];
    }
  }

  setHeight(index: number, height: number): void {
    if (index < 0 || index >= this.count) return;
    const value = height + this.gap;
    const delta = value - this.values[index];
    this.values[index] = value;
    for (let i = index + 1; i <= this.count; i += i & -i) this.tree[i] += delta;
  }

  offset(index: number): number {
    let total = 0;
    for (let i = Math.min(this.count, Math.max(0, index)); i > 0; i -= i & -i) total += this.tree[i];
    return total;
  }

  private indexAt(target: number): number {
    let index = 0, sum = 0, bit = 1;
    while (bit * 2 <= this.count) bit *= 2;
    for (; bit; bit = Math.floor(bit / 2)) {
      const next = index + bit;
      if (next <= this.count && sum + this.tree[next] <= target) {
        index = next;
        sum += this.tree[next];
      }
    }
    return Math.min(index, Math.max(0, this.count - 1));
  }

  range(top: number, height: number, overscan: number): { start: number; end: number } {
    if (!this.count) return { start: 0, end: 0 };
    return {
      start: Math.max(0, this.indexAt(Math.max(0, top)) - overscan),
      end: Math.min(this.count, this.indexAt(Math.max(0, top) + Math.max(0, height)) + 1 + overscan)
    };
  }

  hiddenCounts(top: number, height: number): { above: number; below: number } {
    if (!this.count || height <= 0) return { above: 0, below: 0 };
    const start = Math.max(0, top);
    const end = start + height;
    const first = this.indexAt(start);
    const last = this.indexAt(end);
    return {
      above: Math.min(this.count, first + Number(this.offset(first + 1) - this.gap <= start)),
      below: this.count - last - Number(this.offset(last) < end)
    };
  }
}
