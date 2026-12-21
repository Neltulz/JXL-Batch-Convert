import { expect, it } from 'vitest';
import { groupLogActions } from '../../src/renderer/src/lib/group-log-actions';

const entry = (id: number, message: string, level = 'info') => ({ key: `log-${id}`, entry: { id, level, message } });

it('groups matching adjacent routine actions collapsed by default and numbers expanded entries', () => {
  const rows = [{ ...entry(1, 'a.png: Protected original moved.'), batchId: 1, batchTotal: 202 }, { ...entry(2, 'b.png: Protected original moved.'), batchId: 1, batchTotal: 202 }, entry(3, 'c.png: Original moved.')];
  expect(groupLogActions(rows)).toEqual([
    { key: 'action-log-1', actionHeading: 'Protected originals moved', count: 2, total: 202, tone: 'info' }, rows[2]
  ]);
  const grouped = groupLogActions(rows, new Set(['action-log-1']));
  expect(grouped).toEqual([
    { key: 'action-log-1', actionHeading: 'Protected originals moved', count: 2, total: 202, tone: 'info' },
    { key: 'log-1', groupKey: 'action-log-1', actionFile: 'a.png', entry: rows[0].entry, position: 1, total: 202 },
    { key: 'log-2', groupKey: 'action-log-1', actionFile: 'b.png', entry: rows[1].entry, position: 2, total: 202 },
    rows[2]
  ]);
  expect(rows).toHaveLength(3);
});

it('groups successful conversions while keeping problems separate', () => {
  const first = { key: 'result-a', fileId: 'a', batchId: 1, batchTotal: 202, result: { name: 'a.png', status: 'success' as const } };
  const second = { key: 'result-b', fileId: 'b', batchId: 1, batchTotal: 202, result: { name: 'b.png', status: 'success' as const } };
  const failure = { key: 'result-c', fileId: 'c', result: { name: 'c.png', status: 'error' as const } };
  const rows = [first, second, failure];
  expect(groupLogActions(rows)).toEqual([{ key: 'converted-result-a', actionHeading: 'Successfully converted', count: 2, total: 202, tone: 'success' }, failure]);
  expect(groupLogActions(rows, new Set(['converted-result-a']))).toEqual([
    { key: 'converted-result-a', actionHeading: 'Successfully converted', count: 2, total: 202, tone: 'success' },
    { ...first, groupKey: 'converted-result-a', groupPosition: 1, groupTotal: 202 }, { ...second, groupKey: 'converted-result-a', groupPosition: 2, groupTotal: 202 }, failure
  ]);
});

it('keeps warnings, errors, unknown messages and retry actions separate', () => {
  const rows = [entry(1, 'a.png: Protected original moved.'), entry(2, 'b.png: Protected original moved.', 'warning'),
    entry(3, 'c.png: Protected original moved.'), entry(4, 'd.png: Protected original moved; review.'),
    { ...entry(5, 'e.png: Protected original moved.'), entry: { ...entry(5, '').entry, message: 'e.png: Protected original moved.', moveRetryId: 'retry' } }];
  expect(groupLogActions(rows)).toEqual(rows);
});

it('keeps different batches separate and never invents a total', () => {
  const first = { key: 'result-a', fileId: 'a', batchId: 1, batchTotal: 202, result: { name: 'a', status: 'success' as const } };
  const second = { key: 'result-b', fileId: 'b', batchId: 2, batchTotal: 17, result: { name: 'b', status: 'success' as const } };
  const unknown = { key: 'result-c', fileId: 'c', batchId: 3, result: { name: 'c', status: 'success' as const } };
  expect(groupLogActions([first, second, unknown])).toEqual([
    { key: 'converted-result-a', actionHeading: 'Successfully converted', count: 1, total: 202, tone: 'success' },
    { key: 'converted-result-b', actionHeading: 'Successfully converted', count: 1, total: 17, tone: 'success' },
    { key: 'converted-result-c', actionHeading: 'Successfully converted', count: 1, tone: 'success' }
  ]);
});

it('groups interleaved conversions by batch while preserving intervening warnings', () => {
  const a = { key: 'result-a', fileId: 'a', batchId: 1, batchTotal: 2, result: { name: 'a', status: 'success' as const } };
  const b = { key: 'result-b', fileId: 'b', batchId: 1, batchTotal: 2, result: { name: 'b', status: 'success' as const } };
  const warning = entry(3, 'Original needs review', 'warning');
  expect(groupLogActions([a, warning, b])).toEqual([
    { key: 'converted-result-a', actionHeading: 'Successfully converted', count: 2, total: 2, tone: 'success' }, warning
  ]);
  expect(groupLogActions([a, warning, b], new Set(['converted-result-a']))).toEqual([
    { key: 'converted-result-a', actionHeading: 'Successfully converted', count: 2, total: 2, tone: 'success' },
    { ...a, groupKey: 'converted-result-a', groupPosition: 1, groupTotal: 2 },
    { ...b, groupKey: 'converted-result-a', groupPosition: 2, groupTotal: 2 }, warning
  ]);
});

it('groups interleaved move warnings by batch and kind while preserving retry details', () => {
  const warning = (id: number, batchId = 1) => ({
    ...entry(id, ''), batchId, batchTotal: 202,
    entry: { id, level: 'warning', message: `${id}.png: Protected move requires review: locked`, moveRetryId: String(id) }
  });
  const other = { ...entry(3, 'a.png: Protected move requires review: catalog update failed', 'warning'), batchId: 1 };
  const rows = [warning(1), warning(2, 2), other, warning(4)];
  const heading = { key: 'warning-log-1', actionHeading: 'Protected move requires review: locked', tone: 'warning', count: 2, total: 202 };
  expect(groupLogActions(rows)).toEqual([heading, rows[1], other]);
  expect(groupLogActions(rows, new Set([heading.key]))).toEqual([
    heading, { ...rows[0], groupKey: heading.key, groupPosition: 1, groupTotal: 202 },
    { ...rows[3], groupKey: heading.key, groupPosition: 2, groupTotal: 202 }, rows[1], other
  ]);
});
