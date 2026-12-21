type Placement = { gap: number; side: 'before' | 'after' };
export interface GroupDragPlan<T> {
  original: T[];
  sourceId: string;
  selected: Set<string>;
  group: T[];
  remaining: T[];
  targetToGap: Map<string, Placement>;
}

/** Snapshot the selection once; hover only looks up a target, without moving rows. */
export function createGroupDragPlan<T extends { id: string }>(
  original: T[], sourceId: string, selection: ReadonlySet<string>
): GroupDragPlan<T> | null {
  if (!selection.has(sourceId)) return null;
  const selected = new Set(original.filter((item) => selection.has(item.id)).map((item) => item.id));
  if (selected.size < 2) return null;
  const sourceIndex = original.findIndex((item) => item.id === sourceId);
  if (sourceIndex < 0) return null;
  const group: T[] = [];
  const remaining: T[] = [];
  const targetToGap = new Map<string, Placement>();
  original.forEach((item, index) => {
    if (selected.has(item.id)) group.push(item);
    else {
      const side = index < sourceIndex ? 'before' : 'after';
      targetToGap.set(item.id, { gap: remaining.length + Number(side === 'after'), side });
      remaining.push(item);
    }
  });
  return { original: original.slice(), sourceId, selected, group, remaining, targetToGap };
}

export function moveGroupToTarget<T>(plan: GroupDragPlan<T>, targetId: string): { files: T[]; side: 'before' | 'after'; targetId: string } | null {
  const target = plan.targetToGap.get(targetId);
  if (!target) return null;
  return {
    files: [...plan.remaining.slice(0, target.gap), ...plan.group, ...plan.remaining.slice(target.gap)],
    side: target.side,
    targetId
  };
}
