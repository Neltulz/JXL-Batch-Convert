import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(async () => {
  hideTooltip(undefined, true);
  await cleanup();
  vi.restoreAllMocks();
});

it('shows the recommended effort and CPU-aware automatic settings', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  const root = render(EncodingSettings, {
    settings: model.settings,
    disabled: false,
    cpu: { model: 'Example CPU', logicalThreads: 16, recommendedJobs: 8 },
    onchange: vi.fn()
  });
  flushSync(() => root.querySelector<HTMLElement>('[aria-label="About Effort"]')!.focus());
  expect(document.querySelector('.no-lag-tooltip-heading')?.textContent).toBe('Encoding effort');
  expect(document.querySelector('.no-lag-tooltip-footer')?.textContent).toContain('7');
  const cpu = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find((node) =>
    node.textContent?.includes('CPU & Jobs')
  )!;
  flushSync(() => cpu.click());
  flushSync(() => root.querySelector<HTMLElement>('[aria-label="About Jobs at once"]')!.focus());
  expect(document.querySelector('.no-lag-tooltip-footer')?.textContent).toContain('8 jobs');
  hideTooltip(undefined, true);
  restorePopover();
});
