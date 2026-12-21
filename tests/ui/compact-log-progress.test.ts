import { expect, it } from 'vitest';
import { compactLogProgress } from '../../src/renderer/src/lib/compact-log-progress';

const entry = (id: number, message: string, level = 'info') => ({ key: `log-${id}`, entry: { id, level, message } });

it('shows the latest adjacent source-check progress with a stable row key', () => {
  const rows = [
    entry(1, 'Checking source files and planning output paths (16 files).'),
    entry(2, 'Checked 4 of 16 source files.'),
    entry(3, 'Checked 5 of 16 source files.'),
    entry(4, 'Checked 16 of 16 source files.'),
    entry(5, 'Started batch: 16 files.')
  ];
  const compacted = compactLogProgress(rows);
  expect(compacted.map((row) => row.entry.message)).toEqual(['Checked 16 of 16 source files.', 'Started batch: 16 files.']);
  expect(compacted[0].key).toBe('log-1');
  expect(rows).toHaveLength(5);
});

it('preserves warnings, separate runs, other messages, and inconsistent progress', () => {
  const rows = [entry(1, 'Checked 2 of 4 source files.'), entry(2, 'Check warning', 'warning'),
    entry(3, 'Checked 3 of 4 source files.'), entry(4, 'Checked 1 of 4 source files.'),
    entry(5, 'Checked 2 of 5 source files.'), entry(6, 'Checked 7 of 5 source files.'),
    entry(7, 'Checked 3 of 5 source files.', 'error')];
  expect(compactLogProgress(rows)).toEqual(rows);
});
