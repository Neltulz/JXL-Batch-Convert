import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ReadOnlyRecovery from '../../src/renderer/src/components/files/ReadOnlyRecovery.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { RecycleReview } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });

it('shows recorded recycle states and malformed records without action controls', () => {
  const states: RecycleReview['disposition'][] = ['intent-outcome-unknown', 'staged-needs-review', 'handoff-attempted-unknown', 'handoff-returned-unverified', 'invalid-needs-review'];
  const recycle: RecycleReview[] = states.map((disposition, index) => ({ id: `record-${index}`, disposition, sourcePath: index === 4 ? null : 'C:\\source.png', outputPath: null, stagingPath: index === 4 ? null : 'C:\\staging\\file.original', issues: index === 4 ? ['Malformed record'] : [] }));
  const root = render(ReadOnlyRecovery, { entries: [], originals: [], results: [], recycle });
  for (const trigger of root.querySelectorAll<HTMLElement>('[role="button"]')) flushSync(() => trigger.click());
  expect(root.textContent).toContain('staging outcome unknown');
  expect(root.textContent).toContain('Handoff attempted · outcome unknown');
  expect(root.textContent).toContain('recycle status unverified');
  expect(root.textContent).toContain('Malformed record');
  expect(root.textContent).toContain('C:\\staging\\file.original');
  expect(root.querySelectorAll('button')).toHaveLength(0);
});

it('loads recycle records from read-only bootstrap without invoking actions', async () => {
  const recycleReviews: RecycleReview[] = [{ id: 'bad', disposition: 'invalid-needs-review', sourcePath: null, outputPath: null, stagingPath: null, issues: ['Unreadable'] }];
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { bootstrap: vi.fn(async () => ({ info: { title: 'JXL', version: '0.2.15', settingsPath: '', encoderExists: true }, settings: defaultSettings(), window: { maximized: false }, recycleReviews })), startBatch } });
  const model = new AppController(); await model.initializeReadOnly();
  expect(model.recycleReviews).toEqual(recycleReviews);
  expect(startBatch).not.toHaveBeenCalled();
});
