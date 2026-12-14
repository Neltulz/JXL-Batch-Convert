import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { Settings } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('shows detected CPU recommendations and allows manual zero-thread encoding', () => {
  const settings = new AppController().settings;
  settings.maxJobs = 8;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    cpu: { model: 'Example CPU', logicalThreads: 16, recommendedJobs: 8 },
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const heading = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find((node) =>
    node.textContent?.includes('CPU & Jobs')
  )!;
  flushSync(() => heading.click());
  expect(root.querySelector('[aria-label="About automatic CPU balancing"]')).not.toBeNull();
  const label = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === 'Encoder threads per job'
  )!;
  const numeric = root.querySelector<HTMLInputElement>(`[id="${label.htmlFor}"]`)!;
  expect(numeric.disabled).toBe(true);
  expect(numeric.value).toBe('2');
  const toggle = root.querySelector<HTMLInputElement>('[role="switch"]')!;
  const jobsLabel = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === 'Jobs at once'
  )!;
  const jobs = root.querySelector<HTMLInputElement>(`[id="${jobsLabel.htmlFor}"]`)!;
  expect(jobs.disabled).toBe(true);
  expect(jobs.value).toBe('8');
  flushSync(() => toggle.click());
  expect(settings.encoderThreads).toBe(2);
  expect(numeric.disabled).toBe(false);
  expect(jobs.disabled).toBe(false);
  flushSync(() => {
    numeric.value = '0';
    numeric.dispatchEvent(new Event('input', { bubbles: true }));
    numeric.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(settings.encoderThreads).toBe(0);
  flushSync(() => {
    jobs.value = '3';
    jobs.dispatchEvent(new Event('input', { bubbles: true }));
    jobs.dispatchEvent(new Event('change', { bubbles: true }));
  });
  flushSync(() => toggle.click());
  expect(settings.encoderThreads).toBe('auto');
  expect(settings.maxJobs).toBe(3);
  expect(jobs.disabled).toBe(true);
  expect(jobs.value).toBe('8');
  flushSync(() => toggle.click());
  expect(settings.encoderThreads).toBe(0);
  expect(jobs.value).toBe('3');
});
