import { afterEach, expect, it } from 'vitest';
import BatchSummary from '../../src/renderer/src/components/BatchSummary.svelte';
import type { BatchSummary as Summary } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(cleanup);

const summary: Summary = {
  succeeded: 4,
  failed: 0,
  skipped: 0,
  cancelled: false,
  inputBytes: 2048,
  outputBytes: 1024,
  elapsedMs: 2250
};

it('reports a batch-level failure even without individual failed files', () => {
  const root = render(BatchSummary, { summary: { ...summary, succeeded: 0, workerFailed: true } });
  expect(root.querySelector('h3')?.textContent).toBe('Batch failed');
  expect(root.querySelector('[role="status"]')?.getAttribute('data-tone')).toBe('danger');
});

it('reports savings and elapsed time for the converted files', () => {
  const root = render(BatchSummary, { summary });
  expect(root.querySelector('[role="status"]')?.getAttribute('data-tone')).toBe('success');
  expect(root.querySelector('h3')?.textContent).toBe('Batch complete');
  expect(root.textContent).toContain('Elapsed 2.3 s');
  expect(root.textContent).toContain('2.0 KB source → 1.0 KB JXL');
  expect(root.textContent).toMatch(/1\.0 KB smaller\s*\(50%\)/);
});

it('labels failures, review, and skipped files separately from size growth', () => {
  const root = render(BatchSummary, {
    summary: { ...summary, failed: 2, needsReview: 1, skipped: 3, outputBytes: 3072 }
  });
  expect(root.querySelector('h3')?.textContent).toBe('Batch complete with issues');
  expect(root.querySelector('[role="status"]')?.getAttribute('data-tone')).toBe('danger');
  expect([...root.querySelectorAll('dl div')].map((group) => [
    group.querySelector('dt')?.textContent,
    group.querySelector('dd')?.textContent
  ])).toEqual([['Converted', '4'], ['Failed', '2'], ['Needs review', '1'], ['Skipped', '3']]);
  expect(root.textContent).toMatch(/1\.0 KB larger\s*\(50%\)/);
});

it('shows a stopped batch without a size comparison when no files converted', () => {
  const root = render(BatchSummary, {
    summary: { ...summary, cancelled: true, succeeded: 0, inputBytes: 0, outputBytes: 0 }
  });
  expect(root.querySelector('h3')?.textContent).toBe('Batch stopped');
  expect(root.querySelector('[role="status"]')?.getAttribute('data-tone')).toBe('warning');
  expect(root.textContent).not.toContain('JXL');
});
