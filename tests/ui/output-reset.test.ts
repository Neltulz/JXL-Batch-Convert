import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);
const pages = [
  [
    'Output filenames',
    { appendNames: true, outputPrefix: '', outputSuffix: '', existingAction: 'rename-new' }
  ],
  ['Output folder', { outputMode: 'subfolder', outputDir: '', subfolder: '_JXLBC_Output' }],
  [
    'Original handling',
    { originalAction: 'move', originalSubfolder: '_JXLBC_Originals', keepOriginalIfNotSmaller: true }
  ],
  [
    'Protected originals',
    {
      protectOriginals: true,
      protectedOriginalAction: 'archive',
      archivePreset: 'ultra',
      archiveThreads: 2,
      archiveThumbnail: true
    }
  ],
  ['Moved original filenames', { originalPrefix: '', originalSuffix: ' [original]' }]
] as const;

it.each(pages)('confirms and resets only %s', (page, patch) => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    appendNames: false,
    outputPrefix: 'pre',
    outputSuffix: 'post',
    existingAction: 'skip',
    outputMode: 'specific',
    outputDir: 'C:\\out',
    subfolder: 'elsewhere',
    originalAction: 'keep',
    originalSubfolder: 'old',
    keepOriginalIfNotSmaller: false,
    protectOriginals: false,
    protectedOriginalAction: 'keep',
    archivePreset: 'fast',
    archiveThreads: 4,
    archiveThumbnail: false,
    originalPrefix: 'x',
    originalSuffix: 'y',
    distance: 2
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
    (node) => node.textContent?.trim() === page
  )!;
  flushSync(() => tab.click());
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (node) => node.textContent?.trim() === "Reset this page's settings"
  )!;
  expect(reset.disabled).toBe(false);
  expect(reset.closest('[role="tabpanel"]')?.getAttribute('aria-labelledby')).toBe(tab.id);
  flushSync(() => reset.click());
  expect(update).not.toHaveBeenCalled();
  const dialog = root.querySelector('dialog')!;
  expect(dialog.textContent).toContain(page);
  const confirm = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
    (node) => node.textContent?.trim() === 'Reset settings'
  )!;
  flushSync(() => confirm.click());
  expect(update).toHaveBeenCalledWith({ ...model.settings, ...patch });
});

it('disables reset on default pages and preserves settings on cancellation', () => {
  const model = new AppController();
  model.ready = true;
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (node) => node.textContent?.trim() === "Reset this page's settings"
  )!;
  for (const tab of root.querySelectorAll<HTMLButtonElement>('[role="tab"]')) {
    flushSync(() => tab.click());
    expect(reset.disabled).toBe(true);
  }
  flushSync(() => {
    model.settings.originalSuffix = 'changed';
  });
  expect(reset.disabled).toBe(false);
  flushSync(() => reset.click());
  const cancel = [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find(
    (node) => node.textContent?.trim() === 'Cancel'
  )!;
  flushSync(() => cancel.click());
  expect(update).not.toHaveBeenCalled();
});
