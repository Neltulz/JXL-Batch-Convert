import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ActiveConversionPanel from '../../src/renderer/src/components/ActiveConversionPanel.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); vi.useRealTimers(); });

it('shows only active jobs and the current batch phase while running', () => {
  const model = new AppController();
  model.running = true;
  model.staging = true;
  model.total = 4;
  model.staged = 1;
  model.handleConversion({ type: 'job-started', fileId: 'a', name: 'first.png', sourcePath: 'C:\\first.png', phase: 'staging' });
  model.handleConversion({ type: 'job-started', fileId: 'b', name: 'second.jpg', sourcePath: 'C:\\second.jpg', phase: 'publishing' });
  const root = render(ActiveConversionPanel, { model });
  expect(root.textContent).toContain('2 active');
  expect(root.textContent).toContain('first.png');
  expect(root.textContent).toContain('second.jpg');
  expect(root.textContent).toContain('Finalizing');
  expect(root.textContent).toContain('1 / 4');
  expect(root.querySelector('progress')?.getAttribute('aria-label')).toBe('Converting progress');
  flushSync(() => model.handleConversion({ type: 'job-ended', fileId: 'a' }));
  expect(root.textContent).not.toContain('first.png');
  expect(root.textContent).toContain('1 active');
  flushSync(() => { model.running = false; });
  expect(root.querySelector('section')).toBeNull();
});

it('uses the recorded phase start time across remounts and resets for a new phase', () => {
  vi.useFakeTimers();
  vi.setSystemTime(100_000);
  const model = new AppController();
  model.running = true;
  model.handleConversion({ type: 'job-started', fileId: 'a', name: 'first.png', sourcePath: 'C:\\first.png', phase: 'staging', startedAtMs: 90_000 });
  const first = render(ActiveConversionPanel, { model });
  expect(first.textContent).toContain('10 s');
  flushSync(() => vi.advanceTimersByTime(3000));
  expect(first.textContent).toContain('13 s');
  const remounted = render(ActiveConversionPanel, { model });
  expect(remounted.textContent).toContain('13 s');
  flushSync(() => model.handleConversion({ type: 'job-started', fileId: 'a', name: 'first.png', sourcePath: 'C:\\first.png', phase: 'publishing', startedAtMs: 102_000 }));
  expect(remounted.textContent).toContain('Finalizing');
  expect(remounted.textContent).toContain('1 s');
});

it('does not invent a start time for an older restored event', () => {
  const model = new AppController();
  model.running = true;
  model.handleConversion({ type: 'job-started', fileId: 'a', name: 'first.png', sourcePath: 'C:\\first.png', phase: 'staging' });
  const root = render(ActiveConversionPanel, { model });
  expect(root.querySelector('.job-elapsed')?.textContent).toBe('—');
});
