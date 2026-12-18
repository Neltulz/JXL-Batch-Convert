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

it('explains which files are compared and that equal sizes favor lossless', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  const root = render(EncodingSettings, {
    settings: { ...model.settings, preset: 'near-lossless' },
    disabled: false,
    onchange: vi.fn()
  });
  const help = root.querySelector<HTMLElement>('[aria-label="About near-lossless comparison"]')!;
  const label = help.closest('section')?.querySelector('label:has(input[type="checkbox"])');
  expect(label?.textContent?.trim()).toBe(
    'Compare both versions and keep the lossless one if it’s the same size or smaller'
  );
  flushSync(() => help.focus());
  const explanation = document.querySelector('.no-lag-tooltip-body')?.textContent;
  expect(explanation).toContain('encodes each file twice, once near lossless and once pixel lossless');
  expect(explanation).toContain('keeps the smaller file and chooses pixel lossless if the sizes match');
  expect(explanation).toContain('extra time and temporary disk space');
  expect(explanation).toContain('supports PNG and JXL files only');
  hideTooltip(undefined, true);
  restorePopover();
});

it('disables comparison outside the Near lossless preset, preserves its setting and keeps help available', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  const root = render(EncodingSettings, {
    get settings() {
      return model.settings;
    },
    disabled: false,
    onchange: (settings) => {
      model.settings = settings;
    }
  });
  const preset = root.querySelector<HTMLSelectElement>('select:has(option[value="near-lossless"])')!;
  const selectPreset = (value: string) =>
    flushSync(() => {
      preset.value = value;
      preset.dispatchEvent(new Event('change', { bubbles: true }));
    });
  const section = () =>
    [...root.querySelectorAll('h3')]
      .find((heading) => heading.textContent === 'Near-lossless comparison')?.closest('section');
  const checkbox = () => section()?.querySelector<HTMLInputElement>('input[type="checkbox"]');

  expect(section()).toBeDefined();
  expect(checkbox()?.disabled).toBe(true);
  const help = section()!.querySelector<HTMLElement>('[aria-label="About near-lossless comparison"]')!;
  flushSync(() => help.focus());
  expect(document.querySelector('.no-lag-tooltip-body')?.textContent).toContain('Near lossless preset');
  selectPreset('near-lossless');
  expect(checkbox()?.disabled).toBe(false);
  expect(checkbox()?.checked).toBe(true);
  flushSync(() => checkbox()!.click());
  expect(model.settings.compareNearLossless).toBe(false);

  selectPreset('lossless');
  expect(checkbox()?.disabled).toBe(true);
  expect(model.settings.compareNearLossless).toBe(false);

  selectPreset('near-lossless');
  expect(checkbox()?.checked).toBe(false);
  hideTooltip(undefined, true);
  restorePopover();
});
