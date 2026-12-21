import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import OriginalSettings from '../../src/renderer/src/components/OriginalSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('shows default-enabled output date controls with individual and group resets', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    copyOutputCreationTime: false,
    copyOutputModifiedTime: false,
    outputMode: 'original'
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
    (item) => item.textContent?.trim() === 'Output folder'
  )!;
  flushSync(() => tab.click());
  for (const [label, key] of [
    ['Copy creation date', 'copyOutputCreationTime'],
    ['Copy modification date', 'copyOutputModifiedTime']
  ] as const) {
    const input = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')].find(
      (item) => item.closest('label')?.textContent?.trim() === label
    )!;
    expect(input.checked).toBe(false);
    flushSync(() => input.click());
    expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ [key]: true }));
    const reset = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    )!;
    flushSync(() => reset.click());
    expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ [key]: true }));
  }
  const group = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reset Output file dates group to default"]'
  )!;
  flushSync(() => group.click());
  flushSync(() => root.querySelector<HTMLButtonElement>('dialog .variant-danger')!.click());
  expect(update).toHaveBeenLastCalledWith(
    expect.objectContaining({
      copyOutputCreationTime: true,
      copyOutputModifiedTime: true,
      outputMode: 'original'
    })
  );
});

it('resets output controls and groups without changing unrelated settings', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    appendNames: false,
    outputPrefix: 'x',
    existingAction: 'skip',
    distance: 2
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  for (const [label, expected] of [
    ['Append encoding settings to filenames', { appendNames: defaultSettings().appendNames }],
    ['Output filename prefix', { outputPrefix: defaultSettings().outputPrefix }],
    ['Existing output', { existingAction: defaultSettings().existingAction }]
  ] as const) {
    const button = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    )!;
    expect(button, label).not.toBeNull();
    flushSync(() => button.click());
    expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ ...expected, distance: 2 }));
  }
  const group = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reset Output filenames group to default"]'
  )!;
  flushSync(() => group.click());
  flushSync(() => root.querySelector<HTMLButtonElement>('dialog .variant-danger')!.click());
  expect(update).toHaveBeenLastCalledWith(
    expect.objectContaining({ outputPrefix: '', distance: 2 })
  );
});

it('provides protected-original archive resets beside their labels', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    protectOriginals: true,
    protectedOriginalAction: 'archive',
    archivePreset: 'fast',
    archiveThreads: 4,
    archiveThumbnail: false
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
    (item) => item.textContent?.trim() === 'Protected originals'
  )!;
  flushSync(() => tab.click());
  for (const [label, field] of [
    ['7-Zip compression preset', 'archivePreset'],
    ['7-Zip CPU threads', 'archiveThreads'],
    ['Include a medium JXL preview in the archive', 'archiveThumbnail']
  ] as const) {
    const button = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    )!;
    expect(button, label).not.toBeNull();
    flushSync(() => button.click());
    expect(update).toHaveBeenLastCalledWith(
      expect.objectContaining({ [field]: defaultSettings()[field] })
    );
  }
});

it('provides resets for original handling, moved filenames, and the output folder', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    originalAction: 'keep',
    keepOriginalIfNotSmaller: false,
    originalPrefix: 'pre',
    originalSuffix: 'post',
    outputMode: 'specific',
    outputDir: 'C:\\out',
    distance: 3
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  for (const [page, labels] of [
    [
      'Original handling',
      ['After successful conversion', "Keep original in place when output isn't smaller (delete, recycle, or archive)"]
    ],
    ['Moved original filenames', ['Moved original prefix', 'Moved original suffix']],
    ['Output folder', ['Output folder', 'Directory']]
  ] as const) {
    const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
      (item) => item.textContent?.trim() === page
    )!;
    flushSync(() => tab.click());
    for (const label of labels) {
      const button = root.querySelector<HTMLButtonElement>(
        `[aria-label="Reset ${label} to default"]`
      );
      expect(button, label).not.toBeNull();
      flushSync(() => button!.click());
      expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ distance: 3 }));
    }
  }
});

it('resets the originals folder input to the current default rather than its saved value', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...defaultSettings(),
    originalAction: 'move',
    originalSubfolder: '_Originals'
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OriginalSettings, { model, section: 'original-handling' });
  const input = [...root.querySelectorAll<HTMLInputElement>('input')].find(
    (node) => node.value === '_Originals'
  )!;
  const reset = input
    .closest('.input-frame')!
    .querySelector<HTMLButtonElement>('[aria-label="Reset to default"]')!;
  expect(reset.disabled).toBe(false);
  flushSync(() => reset.click());
  expect(update).toHaveBeenLastCalledWith(
    expect.objectContaining({ originalSubfolder: '_JXLBC_Originals' })
  );
});

it.each(['move', 'archive'] as const)(
  'switches protected %s destinations and edits the correct folder',
  (action) => {
    const model = new AppController();
    model.ready = true;
    model.settings = {
      ...defaultSettings(),
      protectedOriginalAction: action,
      protectOriginals: true
    };
    const update = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
      model.settings = settings;
    });
    const root = render(OriginalSettings, { model, section: 'protected-originals' });
    const select = [...root.querySelectorAll<HTMLSelectElement>('select')].find((node) =>
      [...node.options].some((option) => option.value === 'configured')
    )!;
    expect(root.querySelector<HTMLInputElement>('input[maxlength="100"]')?.value).toBe(
      defaultSettings().originalSubfolder
    );
    flushSync(() => {
      select.value = 'custom';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    const input = root.querySelector<HTMLInputElement>('input[maxlength="100"]')!;
    flushSync(() => {
      input.value = 'Protected only';
      input.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(update).toHaveBeenLastCalledWith(
      expect.objectContaining({
        protectedCustomSubfolder: 'Protected only',
        originalSubfolder: defaultSettings().originalSubfolder
      })
    );
    flushSync(() => {
      select.value = 'input';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(root.querySelector('input[maxlength="100"]')).toBeNull();
    expect(model.settings.protectedOriginalDestination).toBe('input');
  }
);
