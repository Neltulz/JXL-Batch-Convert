import { expect, it } from 'vitest';
import { createGroupDragPlan, moveGroupToTarget } from '../../src/renderer/src/components/files/queue-group-reorder';

const rows = (ids: string) => [...ids].map((id) => ({ id }));
const ids = (items: { id: string }[]) => items.map((item) => item.id).join('');

it('moves noncontiguous selections around a target while preserving both relative orders', () => {
  const snapshot = rows('abcdef');
  const plan = createGroupDragPlan(snapshot, 'b', new Set(['b', 'd']))!;
  expect(ids(plan.group)).toBe('bd');
  expect(ids(plan.remaining)).toBe('acef');
  const down = moveGroupToTarget(plan, 'e')!;
  expect(ids(down.files)).toBe('acebdf');
  expect(down.side).toBe('after');
  expect(down.targetId).toBe('e');
  const up = moveGroupToTarget(plan, 'a')!;
  expect(ids(up.files)).toBe('bdacef');
  expect(up.side).toBe('before');
  expect(ids(snapshot)).toBe('abcdef');
});

it('anchors a target between selected files to the dragged source', () => {
  const snapshot = rows('abcdef');
  const selected = new Set(['b', 'd']);
  expect(ids(moveGroupToTarget(createGroupDragPlan(snapshot, 'b', selected)!, 'c')!.files)).toBe('acbdef');
  expect(ids(moveGroupToTarget(createGroupDragPlan(snapshot, 'd', selected)!, 'c')!.files)).toBe('abdcef');
});

it('ignores selected targets, repeated targets are stable, and selecting every row has no drop target', () => {
  const snapshot = rows('abcde');
  const plan = createGroupDragPlan(snapshot, 'b', new Set(['b', 'd']))!;
  expect(moveGroupToTarget(plan, 'b')).toBeNull();
  expect(moveGroupToTarget(plan, 'd')).toBeNull();
  expect(moveGroupToTarget(plan, 'unknown')).toBeNull();
  expect(moveGroupToTarget(plan, 'e')).toEqual(moveGroupToTarget(plan, 'e'));
  const all = createGroupDragPlan(snapshot, 'a', new Set(snapshot.map((item) => item.id)))!;
  for (const row of snapshot) expect(moveGroupToTarget(all, row.id)).toBeNull();
});

it('keeps ordinary single-row dragging separate', () => {
  const snapshot = rows('abcde');
  expect(createGroupDragPlan(snapshot, 'a', new Set(['b', 'd']))).toBeNull();
  expect(createGroupDragPlan(snapshot, 'a', new Set(['a']))).toBeNull();
  expect(createGroupDragPlan(snapshot, 'missing', new Set(['a', 'b']))).toBeNull();
});
