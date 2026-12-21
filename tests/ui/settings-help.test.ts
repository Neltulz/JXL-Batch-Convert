import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { settingsSchema } from '../../src/shared/settings-schema';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(async () => {
  hideTooltip(undefined, true);
  await cleanup();
  vi.restoreAllMocks();
});

it('defaults comparison on and migrates old settings without turning it on', () => {
  const settings = defaultSettings();
  expect(settings.compareNearLossless).toBe(true);
  expect(settings.compareJpegTranscode).toBe(true);
  expect(settings.originalAction).toBe('move');
  expect(settings.protectedOriginalAction).toBe('move');
  expect(settingsSchema.parse({ ...settings, compareNearLossless: false, compareJpegTranscode: false, originalAction: 'keep', protectedOriginalAction: 'keep' }))
    .toMatchObject({ compareNearLossless: false, compareJpegTranscode: false, originalAction: 'keep', protectedOriginalAction: 'keep' });
  expect(settings.compareLosslessThresholdPercent).toBe(1);
  const { compareLosslessThresholdPercent: _, ...legacy } = settings;
  expect(settingsSchema.parse({ ...legacy, compareNearLossless: true }).compareNearLossless).toBe(false);
  expect(settingsSchema.parse({ ...settings, compareNearLossless: true }).compareNearLossless).toBe(true);
  expect(settingsSchema.parse({ ...settings, compareJpegTranscode: true }).compareJpegTranscode).toBe(true);
  expect(settingsSchema.safeParse({ ...settings, compareLosslessThresholdPercent: 11 }).success).toBe(false);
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

it('explains the comparison and the longer compression time', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  const root = render(EncodingSettings, {
    settings: { ...model.settings, preset: 'near-lossless' },
    disabled: false,
    onchange: vi.fn()
  });
  const help = root.querySelector<HTMLElement>('[aria-label="About lossless comparison"]')!;
  const label = help.closest('section')?.querySelector('label:has(input[type="checkbox"])');
  expect(label?.textContent?.trim()).toBe(
    'Prefer pixel lossless when file sizes are close'
  );
  flushSync(() => help.focus());
  const explanation = document.querySelector('.no-lag-tooltip-body')?.textContent;
  expect(explanation).toContain('lossless JPEG transcode');
  expect(explanation).toContain('recovery of the exact original JPEG');
  expect(explanation).toContain('measured against the smallest result');
  expect(explanation).toContain('compression take much longer');
  expect(explanation).toContain('IFF pixel-lossless comparison supports RGB8');
  hideTooltip(undefined, true);
  restorePopover();
});

it('allows comparison for lossy presets, provides a threshold, and disables it for lossless', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  model.settings.compareNearLossless = false;
  model.settings.compareJpegTranscode = false;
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
      .find((heading) => heading.textContent === 'Lossless comparison')?.closest('section');
  const checkbox = () => section()?.querySelector<HTMLInputElement>('input[type="checkbox"]');

  expect(section()).toBeDefined();
  expect(checkbox()?.disabled).toBe(false);
  expect(checkbox()?.checked).toBe(false);
  const help = section()!.querySelector<HTMLElement>('[aria-label="About lossless comparison"]')!;
  flushSync(() => help.focus());
  expect(document.querySelector('.no-lag-tooltip-body')?.textContent).toContain('pixel lossless');
  const threshold = () => section()!.querySelector<HTMLInputElement>('[aria-label="Allow lossless to be larger (%) slider"]')!;
  expect(threshold().disabled).toBe(true);
  flushSync(() => checkbox()!.click());
  expect(model.settings.compareNearLossless).toBe(true);
  expect(threshold().disabled).toBe(false);
  flushSync(() => { threshold().value = '3'; threshold().dispatchEvent(new Event('input', { bubbles: true })); threshold().dispatchEvent(new Event('change', { bubbles: true })); });
  expect(model.settings.compareLosslessThresholdPercent).toBe(3);

  selectPreset('lossless');
  expect(checkbox()?.disabled).toBe(true);
  expect(model.settings.compareNearLossless).toBe(true);

  selectPreset('near-lossless');
  expect(checkbox()?.checked).toBe(true);
  hideTooltip(undefined, true);
  restorePopover();
});

it('allows JPEG transcode comparison independently using the shared threshold', () => {
  const model = new AppController();
  model.settings.compareNearLossless = false;
  model.settings.compareJpegTranscode = false;
  const root = render(EncodingSettings, {
    get settings() { return model.settings; }, disabled: false,
    onchange: (settings) => { model.settings = settings; }
  });
  const section = [...root.querySelectorAll('h3')]
    .find((heading) => heading.textContent === 'Lossless comparison')!.closest('section')!;
  const boxes = section.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
  const threshold = section.querySelector<HTMLInputElement>('[aria-label="Allow lossless to be larger (%) slider"]')!;
  expect(boxes[0].checked).toBe(false);
  expect(boxes[1].checked).toBe(false);
  expect(threshold.disabled).toBe(true);
  flushSync(() => boxes[1].click());
  expect(model.settings.compareJpegTranscode).toBe(true);
  expect(model.settings.compareNearLossless).toBe(false);
  expect(threshold.disabled).toBe(false);
});
